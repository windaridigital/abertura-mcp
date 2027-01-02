#pragma once

#include <QJsonArray>
#include <QJsonObject>
#include <QLocalServer>
#include <QObject>
#include <QString>
#include <QStringList>
#include <QVector>
#include <functional>

namespace abertura {

class UiInspector;

struct ToolAnnotations {
    bool readOnly = false;
    bool destructive = false;
    bool idempotent = false;
    bool openWorld = false;
};

struct ToolHandler {
    QString name;
    QString description;
    QJsonObject inputSchema;
    ToolAnnotations annotations;
    std::function<QJsonObject(const QJsonObject &)> callback;
};

/**
 * Lightweight Tier-1 Abertura MCP server for Qt6 desktop apps.
 *
 * Binds a private Unix Domain Socket in `$XDG_RUNTIME_DIR/abertura/instances/`
 * and handles MCP JSON-RPC 2.0 requests directly on the Qt event loop thread,
 * enabling safe interaction with QML/Qt models and UI state with zero screenshots.
 */
class AberturaServer : public QObject {
    Q_OBJECT

public:
    explicit AberturaServer(QString appId, QString displayName, QObject *parent = nullptr);
    ~AberturaServer() override;

    void setDesktopFile(QString desktopFile);
    void addTrait(const QString &traitId);
    void setContextProvider(std::function<QJsonObject()> provider);

    /**
     * Enables built-in live Qt UI tree inspection (`org.abertura.trait.ui.v1`),
     * registering `ui_snapshot`, `ui_trigger`, and `ui_set_text` so agents can
     * inspect and operate visible buttons, inputs, menus, and dialogs without
     * screenshots.
     */
    void enableUiInspector();

    void registerTool(
        QString name,
        QString description,
        QJsonObject inputSchema,
        ToolAnnotations annotations,
        std::function<QJsonObject(const QJsonObject &)> callback);

    bool start();
    void stop();

    bool isRunning() const { return m_running; }
    QString socketPath() const { return m_socketPath; }
    QString descriptorPath() const { return m_descriptorPath; }
    QString lockPath() const { return m_lockPath; }

private slots:
    void onNewConnection();

private:
    QJsonObject handleRequest(const QJsonObject &req);
    static QString resolveInstancesDir();

    QString m_appId;
    QString m_displayName;
    QString m_desktopFile;
    QStringList m_traits;
    std::function<QJsonObject()> m_contextProvider;
    QVector<ToolHandler> m_tools;

    QLocalServer m_server;
    UiInspector *m_uiInspector = nullptr;
    bool m_running = false;
    int m_lockFd = -1;
    QString m_socketPath;
    QString m_descriptorPath;
    QString m_lockPath;
};

} // namespace abertura
