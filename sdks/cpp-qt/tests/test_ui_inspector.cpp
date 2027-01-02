#include "abertura/AberturaServer.h"

#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLocalSocket>
#include <QQmlApplicationEngine>
#include <QQuickWindow>
#include <QTemporaryDir>

#include <iostream>

static QJsonObject sendRpc(const QString &sockPath, const QJsonObject &req) {
    QLocalSocket sock;
    sock.connectToServer(sockPath);
    if (!sock.waitForConnected(2000)) {
        std::cerr << "Failed to connect to socket\n";
        std::exit(1);
    }
    sock.write(QJsonDocument(req).toJson(QJsonDocument::Compact) + "\n");
    sock.flush();
    while (!sock.canReadLine()) {
        QCoreApplication::processEvents();
        sock.waitForReadyRead(50);
    }
    return QJsonDocument::fromJson(sock.readLine()).object();
}

static QJsonObject callTool(const QString &sockPath, int id, const QString &name,
                            const QJsonObject &args) {
    const QJsonObject resp = sendRpc(
        sockPath,
        QJsonObject{
            {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
            {QStringLiteral("id"), id},
            {QStringLiteral("method"), QStringLiteral("tools/call")},
            {QStringLiteral("params"),
             QJsonObject{
                 {QStringLiteral("name"), name},
                 {QStringLiteral("arguments"), args},
             }},
        });
    return resp.value(QStringLiteral("result"))
        .toObject()
        .value(QStringLiteral("structuredContent"))
        .toObject();
}

int main(int argc, char **argv) {
    QGuiApplication app(argc, argv);

    QTemporaryDir tmpDir;
    if (!tmpDir.isValid()) {
        return 1;
    }
    qputenv("ABERTURA_INSTANCES_DIR", tmpDir.path().toLocal8Bit());

    QQmlApplicationEngine engine;
    const QByteArray qml = R"(
        import QtQuick
        Window {
            id: root
            width: 400
            height: 300
            visible: true
            title: "Inspector Test Window"
            property int clicks: 0
            property int escapeCount: 0
            property string submittedText: ""

            Item {
                anchors.fill: parent
                focus: true
                Keys.onEscapePressed: root.escapeCount += 1

                TextInput {
                    id: searchBox
                    objectName: "searchBox"
                    x: 10; y: 10; width: 200; height: 30
                    text: ""
                    onAccepted: root.submittedText = text
                }

                TextInput {
                    id: secretBox
                    objectName: "secretBox"
                    x: 10; y: 50; width: 200; height: 30
                    echoMode: TextInput.Password
                    text: "super-secret-password"
                }

                Rectangle {
                    id: actionBtn
                    objectName: "actionBtn"
                    x: 10; y: 100; width: 140; height: 36
                    Text {
                        anchors.centerIn: parent
                        text: "Run Action"
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.clicks += 1
                    }
                }

                Flickable {
                    id: scroller
                    objectName: "scroller"
                    x: 10; y: 150; width: 200; height: 120
                    contentWidth: 200
                    contentHeight: 800
                    clip: true
                    Item { width: 200; height: 800 }
                }
            }
        }
    )";
    engine.loadData(qml);
    if (engine.rootObjects().isEmpty()) {
        std::cerr << "Failed to load test QML\n";
        return 1;
    }
    QObject *rootObj = engine.rootObjects().first();
    for (int i = 0; i < 10; ++i) {
        QCoreApplication::processEvents();
    }

    abertura::AberturaServer server(QStringLiteral("uitest"), QStringLiteral("UI Test"));
    server.setContextProvider([]() {
        return QJsonObject{{QStringLiteral("ready"), true}};
    });
    server.enableUiInspector();
    if (!server.start()) {
        std::cerr << "Failed to start server\n";
        return 1;
    }

    // 1. Snapshot live UI
    const QJsonObject snap = callTool(server.socketPath(), 1, QStringLiteral("ui_snapshot"), {});
    if (!snap.value(QStringLiteral("ok")).toBool()) {
        std::cerr << "ui_snapshot failed\n";
        return 1;
    }

    QString searchId;
    QString actionId;
    bool foundPasswordRedacted = false;

    const QJsonArray nodes = snap.value(QStringLiteral("nodes")).toArray();
    for (const QJsonValue &v : nodes) {
        const QJsonObject n = v.toObject();
        const QString objName = n.value(QStringLiteral("object_name")).toString();
        const QString label = n.value(QStringLiteral("label")).toString();
        const QString value = n.value(QStringLiteral("value")).toString();
        if (objName == QStringLiteral("searchBox")) {
            searchId = n.value(QStringLiteral("id")).toString();
        }
        if (objName == QStringLiteral("secretBox")) {
            if (value == QStringLiteral("super-secret-password")) {
                std::cerr << "SECURITY FAILURE: password value was leaked!\n";
                return 1;
            }
            if (value == QStringLiteral("[REDACTED]") &&
                n.value(QStringLiteral("sensitive")).toBool()) {
                foundPasswordRedacted = true;
            }
        }
        if (label == QStringLiteral("Run Action")) {
            actionId = n.value(QStringLiteral("id")).toString();
        }
    }

    if (searchId.isEmpty() || actionId.isEmpty() || !foundPasswordRedacted) {
        std::cerr << "Missing expected UI nodes\n";
        return 1;
    }

    // 2. Trigger custom QML MouseArea button
    const QJsonObject trig = callTool(
        server.socketPath(), 2, QStringLiteral("ui_trigger"),
        QJsonObject{{QStringLiteral("id"), actionId},
                    {QStringLiteral("action"), QStringLiteral("click")}});
    QCoreApplication::processEvents();
    if (!trig.value(QStringLiteral("ok")).toBool() ||
        rootObj->property("clicks").toInt() != 1) {
        std::cerr << "ui_trigger did not click Run Action\n";
        return 1;
    }

    // 3. Send keyboard event (Escape)
    const QJsonObject keyRes = callTool(
        server.socketPath(), 3, QStringLiteral("ui_send_keys"),
        QJsonObject{{QStringLiteral("keys"), QStringLiteral("Escape")}});
    QCoreApplication::processEvents();
    if (!keyRes.value(QStringLiteral("ok")).toBool() ||
        rootObj->property("escapeCount").toInt() != 1) {
        std::cerr << "ui_send_keys did not deliver Escape (count="
                  << rootObj->property("escapeCount").toInt() << ")\n";
        return 1;
    }

    // 4. Scroll Flickable down
    const QJsonObject scrollRes = callTool(
        server.socketPath(), 4, QStringLiteral("ui_scroll"),
        QJsonObject{{QStringLiteral("direction"), QStringLiteral("down")},
                    {QStringLiteral("amount"), 200}});
    QCoreApplication::processEvents();
    if (!scrollRes.value(QStringLiteral("ok")).toBool() ||
        scrollRes.value(QStringLiteral("content_y")).toDouble() < 199.0) {
        std::cerr << "ui_scroll failed: "
                  << QJsonDocument(scrollRes).toJson(QJsonDocument::Compact).toStdString() << "\n";
        return 1;
    }

    // 5. Set text and submit in TextInput
    const QJsonObject setRes = callTool(
        server.socketPath(), 5, QStringLiteral("ui_set_text"),
        QJsonObject{{QStringLiteral("id"), searchId},
                    {QStringLiteral("text"), QStringLiteral("hello abertura")},
                    {QStringLiteral("submit"), true}});
    QCoreApplication::processEvents();
    if (!setRes.value(QStringLiteral("ok")).toBool() ||
        rootObj->property("submittedText").toString() != QStringLiteral("hello abertura")) {
        std::cerr << "ui_set_text did not submit text\n";
        return 1;
    }

    // 6. Live push subscription (resources/subscribe -> notifyContextChanged)
    QLocalSocket subSock;
    subSock.connectToServer(server.socketPath());
    if (!subSock.waitForConnected(2000)) {
        std::cerr << "Failed to connect subscriber socket\n";
        return 1;
    }
    const QJsonObject subReq{
        {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
        {QStringLiteral("id"), 10},
        {QStringLiteral("method"), QStringLiteral("resources/subscribe")},
        {QStringLiteral("params"),
         QJsonObject{{QStringLiteral("uri"), QStringLiteral("abertura://context")}}},
    };
    subSock.write(QJsonDocument(subReq).toJson(QJsonDocument::Compact) + "\n");
    subSock.flush();
    while (!subSock.canReadLine()) {
        QCoreApplication::processEvents();
        subSock.waitForReadyRead(50);
    }
    const QJsonObject subResp = QJsonDocument::fromJson(subSock.readLine()).object();
    if (!subResp.contains(QStringLiteral("result"))) {
        std::cerr << "resources/subscribe failed\n";
        return 1;
    }

    server.notifyContextChanged(QStringLiteral("selection"));
    while (!subSock.canReadLine()) {
        QCoreApplication::processEvents();
        subSock.waitForReadyRead(50);
    }
    const QJsonObject pushNotif = QJsonDocument::fromJson(subSock.readLine()).object();
    if (pushNotif.value(QStringLiteral("method")).toString() !=
        QStringLiteral("notifications/resources/updated")) {
        std::cerr << "Expected push notification, got: "
                  << QJsonDocument(pushNotif).toJson(QJsonDocument::Compact).toStdString() << "\n";
        return 1;
    }

    server.stop();
    std::cout << "test_ui_inspector: ALL 6 CHECKS PASSED\n";
    return 0;
}
