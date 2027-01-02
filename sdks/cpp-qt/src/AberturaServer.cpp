#include "abertura/AberturaServer.h"
#include "UiInspector.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QDir>
#include <QFile>
#include <QJsonDocument>
#include <QLocalSocket>
#include <QSaveFile>

#include <fcntl.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <unistd.h>

namespace abertura {

namespace {
constexpr const char *kProtocolVersion = "2025-03-26";
constexpr const char *kSpecVersion = "0.1";
} // namespace

AberturaServer::AberturaServer(QString appId, QString displayName, QObject *parent)
    : QObject(parent),
      m_appId(std::move(appId)),
      m_displayName(std::move(displayName)) {
    connect(&m_server, &QLocalServer::newConnection, this, &AberturaServer::onNewConnection);
    m_debounceTimer.setSingleShot(true);
    m_debounceTimer.setInterval(30);
    connect(&m_debounceTimer, &QTimer::timeout, this, [this]() {
        const QString reason = std::exchange(m_pendingReason, {});
        notifyContextChanged(reason);
    });
}

AberturaServer::~AberturaServer() {
    stop();
}

void AberturaServer::setDesktopFile(QString desktopFile) {
    m_desktopFile = std::move(desktopFile);
}

void AberturaServer::addTrait(const QString &traitId) {
    if (!m_traits.contains(traitId)) {
        m_traits.append(traitId);
    }
}

void AberturaServer::setContextProvider(std::function<QJsonObject()> provider) {
    m_contextProvider = std::move(provider);
    addTrait(QStringLiteral("org.abertura.trait.context.v1"));
}

void AberturaServer::enableUiInspector() {
    if (!m_uiInspector) {
        m_uiInspector = new UiInspector(this);
    }
}

void AberturaServer::registerTool(
    QString name,
    QString description,
    QJsonObject inputSchema,
    ToolAnnotations annotations,
    std::function<QJsonObject(const QJsonObject &)> callback) {
    m_tools.push_back(ToolHandler{
        std::move(name),
        std::move(description),
        std::move(inputSchema),
        annotations,
        std::move(callback),
    });
}

void AberturaServer::notifyResourceUpdated(const QString &uri, const QJsonObject &meta) {
    if (!m_running || m_subscriptions.isEmpty()) {
        return;
    }
    QJsonObject params{
        {QStringLiteral("uri"), uri},
        {QStringLiteral("app_id"), m_appId},
    };
    if (!meta.isEmpty()) {
        params[QStringLiteral("meta")] = meta;
    }
    const QJsonObject notif{
        {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
        {QStringLiteral("method"), QStringLiteral("notifications/resources/updated")},
        {QStringLiteral("params"), params},
    };
    const QByteArray payload = QJsonDocument(notif).toJson(QJsonDocument::Compact) + "\n";

    for (auto it = m_subscriptions.begin(); it != m_subscriptions.end(); ++it) {
        QLocalSocket *sock = it.key();
        if (sock && sock->state() == QLocalSocket::ConnectedState && it.value().contains(uri)) {
            sock->write(payload);
            sock->flush();
        }
    }
}

void AberturaServer::notifyContextChanged(const QString &reason) {
    QJsonObject meta;
    if (!reason.isEmpty()) {
        meta[QStringLiteral("reason")] = reason;
    }
    notifyResourceUpdated(QStringLiteral("abertura://context"), meta);
}

void AberturaServer::scheduleContextChanged(const QString &reason) {
    if (!reason.isEmpty()) {
        m_pendingReason = reason;
    }
    if (!m_debounceTimer.isActive()) {
        m_debounceTimer.start();
    }
}

QString AberturaServer::resolveInstancesDir() {
    const QByteArray overrideDir = qgetenv("ABERTURA_INSTANCES_DIR");
    if (!overrideDir.trimmed().isEmpty()) {
        return QString::fromLocal8Bit(overrideDir);
    }
    const QByteArray xdgRuntime = qgetenv("XDG_RUNTIME_DIR");
    if (!xdgRuntime.trimmed().isEmpty()) {
        return QString::fromLocal8Bit(xdgRuntime) + QStringLiteral("/abertura/instances");
    }
    return QStringLiteral("/tmp/abertura-%1/instances").arg(::geteuid());
}

bool AberturaServer::start() {
    if (m_running) {
        return true;
    }

    const QString dirPath = resolveInstancesDir();
    QDir dir;
    if (!dir.mkpath(dirPath)) {
        return false;
    }
    ::chmod(dirPath.toLocal8Bit().constData(), 0700);

    const qint64 pid = QCoreApplication::applicationPid();
    const QString base = QStringLiteral("%1/%2.%3").arg(dirPath, m_appId).arg(pid);
    m_socketPath = base + QStringLiteral(".sock");
    m_lockPath = base + QStringLiteral(".lock");
    m_descriptorPath = base + QStringLiteral(".json");

    // Acquire exclusive non-blocking flock so crashes leave no ghost instances.
    m_lockFd = ::open(m_lockPath.toLocal8Bit().constData(), O_CREAT | O_RDWR, 0600);
    if (m_lockFd < 0 || ::flock(m_lockFd, LOCK_EX | LOCK_NB) != 0) {
        stop();
        return false;
    }

    QFile::remove(m_socketPath);
    m_server.setSocketOptions(QLocalServer::UserAccessOption);
    if (!m_server.listen(m_socketPath)) {
        stop();
        return false;
    }
    ::chmod(m_socketPath.toLocal8Bit().constData(), 0600);

    QJsonObject desc;
    desc[QStringLiteral("spec_version")] = QString::fromLatin1(kSpecVersion);
    desc[QStringLiteral("app_id")] = m_appId;
    if (!m_desktopFile.isEmpty()) {
        desc[QStringLiteral("desktop_file")] = m_desktopFile;
    }
    desc[QStringLiteral("name")] = m_displayName;
    desc[QStringLiteral("pid")] = pid;
    desc[QStringLiteral("socket")] = m_socketPath;
    desc[QStringLiteral("lock_file")] = m_lockPath;
    desc[QStringLiteral("traits")] = QJsonArray::fromStringList(m_traits);
    desc[QStringLiteral("started_at")] =
        QDateTime::currentDateTimeUtc().toString(Qt::ISODate);

    QSaveFile out(m_descriptorPath);
    if (!out.open(QIODevice::WriteOnly)) {
        stop();
        return false;
    }
    out.write(QJsonDocument(desc).toJson(QJsonDocument::Indented));
    if (!out.commit()) {
        stop();
        return false;
    }
    ::chmod(m_descriptorPath.toLocal8Bit().constData(), 0600);

    m_running = true;
    return true;
}

void AberturaServer::stop() {
    m_running = false;
    m_debounceTimer.stop();
    m_subscriptions.clear();
    if (m_server.isListening()) {
        m_server.close();
    }
    if (!m_descriptorPath.isEmpty()) {
        QFile::remove(m_descriptorPath);
    }
    if (!m_socketPath.isEmpty()) {
        QFile::remove(m_socketPath);
    }
    if (m_lockFd >= 0) {
        ::flock(m_lockFd, LOCK_UN);
        ::close(m_lockFd);
        m_lockFd = -1;
    }
    if (!m_lockPath.isEmpty()) {
        QFile::remove(m_lockPath);
    }
}

void AberturaServer::onNewConnection() {
    while (QLocalSocket *socket = m_server.nextPendingConnection()) {
        connect(socket, &QLocalSocket::readyRead, this, [this, socket]() {
            while (socket->canReadLine()) {
                const QByteArray line = socket->readLine().trimmed();
                if (line.isEmpty()) {
                    continue;
                }
                QJsonParseError err{};
                const QJsonDocument doc = QJsonDocument::fromJson(line, &err);
                if (err.error != QJsonParseError::NoError || !doc.isObject()) {
                    QJsonObject errResp{
                        {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
                        {QStringLiteral("id"), QJsonValue::Null},
                        {QStringLiteral("error"),
                         QJsonObject{
                             {QStringLiteral("code"), -32700},
                             {QStringLiteral("message"), QStringLiteral("parse error")},
                         }},
                    };
                    socket->write(QJsonDocument(errResp).toJson(QJsonDocument::Compact) + "\n");
                    socket->flush();
                    continue;
                }

                const QJsonObject req = doc.object();
                if (!req.contains(QStringLiteral("id"))) {
                    // Notification; no response
                    continue;
                }
                const QJsonObject resp = handleRequest(req, socket);
                socket->write(QJsonDocument(resp).toJson(QJsonDocument::Compact) + "\n");
                socket->flush();
            }
        });
        connect(socket, &QLocalSocket::disconnected, this, [this, socket]() {
            m_subscriptions.remove(socket);
            socket->deleteLater();
        });
    }
}

QJsonObject AberturaServer::handleRequest(const QJsonObject &req, QLocalSocket *socket) {
    const QJsonValue id = req.value(QStringLiteral("id"));
    const QString method = req.value(QStringLiteral("method")).toString();
    const QJsonObject params = req.value(QStringLiteral("params")).toObject();

    auto ok = [&id](const QJsonObject &result) {
        return QJsonObject{
            {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
            {QStringLiteral("id"), id},
            {QStringLiteral("result"), result},
        };
    };
    auto fail = [&id](int code, const QString &message) {
        return QJsonObject{
            {QStringLiteral("jsonrpc"), QStringLiteral("2.0")},
            {QStringLiteral("id"), id},
            {QStringLiteral("error"),
             QJsonObject{
                 {QStringLiteral("code"), code},
                 {QStringLiteral("message"), message},
             }},
        };
    };

    if (method == QStringLiteral("initialize")) {
        return ok(QJsonObject{
            {QStringLiteral("protocolVersion"), QString::fromLatin1(kProtocolVersion)},
            {QStringLiteral("capabilities"),
             QJsonObject{
                 {QStringLiteral("tools"), QJsonObject{}},
                 {QStringLiteral("resources"), QJsonObject{{QStringLiteral("subscribe"), true}}},
             }},
            {QStringLiteral("serverInfo"),
             QJsonObject{
                 {QStringLiteral("name"), m_appId},
                 {QStringLiteral("version"), QStringLiteral("0.1.0")},
             }},
        });
    }

    if (method == QStringLiteral("server/discover")) {
        return ok(QJsonObject{
            {QStringLiteral("resultType"), QStringLiteral("complete")},
            {QStringLiteral("supportedVersions"),
             QJsonArray{QStringLiteral("2025-03-26"), QStringLiteral("2026-07-28")}},
            {QStringLiteral("capabilities"),
             QJsonObject{
                 {QStringLiteral("tools"), QJsonObject{}},
                 {QStringLiteral("resources"), QJsonObject{{QStringLiteral("subscribe"), true}}},
             }},
        });
    }

    if (method == QStringLiteral("ping")) {
        return ok(QJsonObject{});
    }

    if (method == QStringLiteral("tools/list")) {
        QJsonArray arr;
        for (const auto &t : m_tools) {
            arr.append(QJsonObject{
                {QStringLiteral("name"), t.name},
                {QStringLiteral("description"), t.description},
                {QStringLiteral("inputSchema"), t.inputSchema},
                {QStringLiteral("annotations"),
                 QJsonObject{
                     {QStringLiteral("readOnlyHint"), t.annotations.readOnly},
                     {QStringLiteral("destructiveHint"), t.annotations.destructive},
                     {QStringLiteral("idempotentHint"), t.annotations.idempotent},
                     {QStringLiteral("openWorldHint"), t.annotations.openWorld},
                 }},
            });
        }
        return ok(QJsonObject{{QStringLiteral("tools"), arr}});
    }

    if (method == QStringLiteral("resources/list")) {
        QJsonArray arr;
        if (m_contextProvider) {
            arr.append(QJsonObject{
                {QStringLiteral("uri"), QStringLiteral("abertura://context")},
                {QStringLiteral("name"), m_displayName + QStringLiteral(" Context")},
                {QStringLiteral("mimeType"), QStringLiteral("application/json")},
            });
        }
        return ok(QJsonObject{{QStringLiteral("resources"), arr}});
    }

    if (method == QStringLiteral("resources/subscribe")) {
        const QString uri = params.value(QStringLiteral("uri")).toString();
        if (uri == QStringLiteral("abertura://context") && m_contextProvider) {
            if (socket) {
                m_subscriptions[socket].insert(uri);
            }
            return ok(QJsonObject{});
        }
        return fail(-32602, QStringLiteral("unknown subscribable resource: ") + uri);
    }

    if (method == QStringLiteral("resources/unsubscribe")) {
        const QString uri = params.value(QStringLiteral("uri")).toString();
        if (socket && m_subscriptions.contains(socket)) {
            m_subscriptions[socket].remove(uri);
        }
        return ok(QJsonObject{});
    }

    if (method == QStringLiteral("resources/read")) {
        const QString uri = params.value(QStringLiteral("uri")).toString();
        if (uri == QStringLiteral("abertura://context") && m_contextProvider) {
            const QJsonObject ctx = m_contextProvider();
            const QString text =
                QString::fromUtf8(QJsonDocument(ctx).toJson(QJsonDocument::Compact));
            return ok(QJsonObject{
                {QStringLiteral("contents"),
                 QJsonArray{QJsonObject{
                     {QStringLiteral("uri"), uri},
                     {QStringLiteral("mimeType"), QStringLiteral("application/json")},
                     {QStringLiteral("text"), text},
                 }}},
            });
        }
        return fail(-32602, QStringLiteral("unknown resource: ") + uri);
    }

    if (method == QStringLiteral("tools/call")) {
        const QString name = params.value(QStringLiteral("name")).toString();
        const QJsonObject args = params.value(QStringLiteral("arguments")).toObject();
        for (const auto &t : m_tools) {
            if (t.name == name) {
                const QJsonObject out = t.callback(args);
                const QString text =
                    QString::fromUtf8(QJsonDocument(out).toJson(QJsonDocument::Compact));
                return ok(QJsonObject{
                    {QStringLiteral("content"),
                     QJsonArray{QJsonObject{
                         {QStringLiteral("type"), QStringLiteral("text")},
                         {QStringLiteral("text"), text},
                     }}},
                    {QStringLiteral("structuredContent"), out},
                    {QStringLiteral("isError"), false},
                });
            }
        }
        return fail(-32602, QStringLiteral("unknown tool: ") + name);
    }

    return fail(-32601, QStringLiteral("method not found: ") + method);
}

} // namespace abertura
