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
            property string submittedText: ""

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
        std::cerr << "Missing expected UI nodes: searchId=" << searchId.toStdString()
                  << " actionId=" << actionId.toStdString()
                  << " passwordRedacted=" << foundPasswordRedacted << "\n"
                  << QJsonDocument(snap).toJson(QJsonDocument::Indented).toStdString() << "\n";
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
        std::cerr << "ui_trigger did not click Run Action (clicks="
                  << rootObj->property("clicks").toInt() << ")\n";
        return 1;
    }

    // 3. Set text and submit in TextInput
    const QJsonObject setRes = callTool(
        server.socketPath(), 3, QStringLiteral("ui_set_text"),
        QJsonObject{{QStringLiteral("id"), searchId},
                    {QStringLiteral("text"), QStringLiteral("hello abertura")},
                    {QStringLiteral("submit"), true}});
    QCoreApplication::processEvents();
    if (!setRes.value(QStringLiteral("ok")).toBool() ||
        rootObj->property("submittedText").toString() != QStringLiteral("hello abertura")) {
        std::cerr << "ui_set_text did not submit text (got '"
                  << rootObj->property("submittedText").toString().toStdString() << "')\n";
        return 1;
    }

    server.stop();
    std::cout << "test_ui_inspector: ALL CHECKS PASSED\n";
    return 0;
}
