#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QPointer>
#include <QRectF>
#include <QString>

#ifdef ABERTURA_QT_HAS_GUI
#include <QAccessible>
#include <QWindow>
#endif

namespace abertura {

class AberturaServer;

/**
 * In-process live UI tree inspector for Qt6 (Qt Quick & Qt Widgets) applications.
 *
 * Registers the `org.abertura.trait.ui.v1` tools (`ui_snapshot`, `ui_trigger`,
 * `ui_set_text`, `ui_send_keys`, `ui_scroll`) on an AberturaServer so agents
 * can inspect and interact with visible controls, popups, keyboards, and
 * scrollable views without screenshots.
 */
class UiInspector : public QObject {
    Q_OBJECT

public:
    explicit UiInspector(AberturaServer *server);

    QJsonObject snapshot(const QJsonObject &args);
    QJsonObject trigger(const QJsonObject &args);
    QJsonObject setText(const QJsonObject &args);
    QJsonObject sendKeys(const QJsonObject &args);
    QJsonObject scroll(const QJsonObject &args);

private:
    struct NodeRef {
        QPointer<QObject> target;
#ifdef ABERTURA_QT_HAS_GUI
        QPointer<QWindow> window;
        QAccessible::Id accessibleId = 0;
#endif
        QRectF sceneRect;
        QString role;
        bool isQuick = false;
        bool isPassword = false;
    };

    quint64 m_snapshotId = 0;
    QHash<QString, NodeRef> m_nodes;
};

} // namespace abertura
