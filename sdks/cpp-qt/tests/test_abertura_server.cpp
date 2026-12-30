#include "abertura/AberturaServer.h"

#include <QCoreApplication>
#include <QFile>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLocalSocket>
#include <QTemporaryDir>

#include <iostream>
#include <sys/stat.h>

static QJsonObject sendRpc(const QString &sockPath, const QJsonObject &req) {
    QLocalSocket sock;
    sock.connectToServer(sockPath);
    if (!sock.waitForConnected(2000)) {
        std::cerr << "Failed to connect to socket: " << sockPath.toStdString() << "\n";
        std::exit(1);
    }
    sock.write(QJsonDocument(req).toJson(QJsonDocument::Compact) + "\n");
    sock.flush();
    while (!sock.canReadLine()) {
        QCoreApplication::processEvents();
        sock.waitForReadyRead(50);
    }
    const QByteArray line = sock.readLine();
    return QJsonDocument::fromJson(line).object();
}

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);

    QTemporaryDir tmpDir;
    if (!tmpDir.isValid()) {
        return 1;
    }
    qputenv("ABERTURA_INSTANCES_DIR", tmpDir.path().toLocal8Bit());

    QString docText = QStringLiteral("Hello Abertura");
    abertura::AberturaServer server(QStringLiteral("testnote"), QStringLiteral("Test Note"));
    server.addTrait(QStringLiteral("org.abertura.trait.document.v1"));
    server.setContextProvider([&]() {
        return QJsonObject{
            {QStringLiteral("length"), docText.size()},
            {QStringLiteral("preview"), docText},
        };
    });
    abertura::ToolAnnotations readOnlyAnn;
    readOnlyAnn.readOnly = true;
    server.registerTool(
        QStringLiteral("get_content"),
        QStringLiteral("Read current note"),
        QJsonObject{{QStringLiteral("type"), QStringLiteral("object")}},
        readOnlyAnn,
        [&](const QJsonObject &) {
            return QJsonObject{{QStringLiteral("content"), docText}};
        });
    abertura::ToolAnnotations writeAnn;
    writeAnn.readOnly = false;
    server.registerTool(
        QStringLiteral("insert_text"),
        QStringLiteral("Append text"),
        QJsonObject{
            {QStringLiteral("type"), QStringLiteral("object")},
            {QStringLiteral("required"), QJsonArray{QStringLiteral("text")}},
            {QStringLiteral("properties"),
             QJsonObject{{QStringLiteral("text"),
                          QJsonObject{{QStringLiteral("type"), QStringLiteral("string")}}}}},
        },
        writeAnn,
        [&](const QJsonObject &args) {
            docText += args.value(QStringLiteral("text")).toString();
            return QJsonObject{{QStringLiteral("ok"), true}, {QStringLiteral("content"), docText}};
        });

    if (!server.start()) {
        std::cerr << "AberturaServer::start() failed\n";
        return 1;
    }

    // Verify 0600 socket permissions
    struct stat st{};
    if (::stat(server.socketPath().toLocal8Bit().constData(), &st) != 0 ||
        (st.st_mode & 0777) != 0600) {
        std::cerr << "Expected 0600 socket permissions\n";
        return 1;
    }

    // Verify resources/read abertura://context
    auto ctxResp = sendRpc(
        server.socketPath(),
        QJsonObject{
            {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
            {QStringLiteral("id"), 1},
            {QStringLiteral("method"), QStringLiteral("resources/read")},
            {QStringLiteral("params"),
             QJsonObject{{QStringLiteral("uri"), QStringLiteral("abertura://context")}}},
        });
    const QString ctxText = ctxResp.value(QStringLiteral("result"))
                                .toObject()
                                .value(QStringLiteral("contents"))
                                .toArray()
                                .at(0)
                                .toObject()
                                .value(QStringLiteral("text"))
                                .toString();
    if (!ctxText.contains(QStringLiteral("Hello Abertura"))) {
        std::cerr << "Unexpected context: " << ctxText.toStdString() << "\n";
        return 1;
    }

    // Verify tools/call insert_text
    auto callResp = sendRpc(
        server.socketPath(),
        QJsonObject{
            {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
            {QStringLiteral("id"), 2},
            {QStringLiteral("method"), QStringLiteral("tools/call")},
            {QStringLiteral("params"),
             QJsonObject{
                 {QStringLiteral("name"), QStringLiteral("insert_text")},
                 {QStringLiteral("arguments"),
                  QJsonObject{{QStringLiteral("text"), QStringLiteral(" World!")}}},
             }},
        });
    const QString updated = callResp.value(QStringLiteral("result"))
                                .toObject()
                                .value(QStringLiteral("structuredContent"))
                                .toObject()
                                .value(QStringLiteral("content"))
                                .toString();
    if (updated != QStringLiteral("Hello Abertura World!")) {
        std::cerr << "Unexpected updated text: " << updated.toStdString() << "\n";
        return 1;
    }

    const QString descPath = server.descriptorPath();
    const QString sockPath = server.socketPath();
    server.stop();
    if (QFile::exists(descPath) || QFile::exists(sockPath)) {
        std::cerr << "Expected descriptor and socket cleanup on stop()\n";
        return 1;
    }

    std::cout << "test_abertura_server: ALL CHECKS PASSED\n";
    return 0;
}
