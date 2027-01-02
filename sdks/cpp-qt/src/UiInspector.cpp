#include "UiInspector.h"
#include "abertura/AberturaServer.h"

#include <QCoreApplication>
#include <QJsonArray>
#include <QMetaMethod>
#include <QMetaObject>
#include <QMetaProperty>
#include <QSet>
#include <QVariant>

#ifdef ABERTURA_QT_HAS_GUI
#include <QAccessible>
#include <QAccessibleActionInterface>
#include <QAccessibleEditableTextInterface>
#include <QAccessibleInterface>
#include <QAccessibleValueInterface>
#include <QGuiApplication>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QWindow>
#endif

#ifdef ABERTURA_QT_HAS_QUICK
#include <QQuickItem>
#include <QQuickWindow>
#endif

namespace abertura {

namespace {

#ifdef ABERTURA_QT_HAS_GUI

QString accessibleRoleName(QAccessible::Role role) {
    switch (role) {
    case QAccessible::PushButton:
    case QAccessible::ButtonDropDown:
    case QAccessible::ButtonMenu:
        return QStringLiteral("button");
    case QAccessible::CheckBox:
        return QStringLiteral("checkbox");
    case QAccessible::RadioButton:
        return QStringLiteral("radio");
    case QAccessible::EditableText:
        return QStringLiteral("textfield");
    case QAccessible::ComboBox:
        return QStringLiteral("combobox");
    case QAccessible::MenuItem:
        return QStringLiteral("menuitem");
    case QAccessible::MenuBar:
    case QAccessible::PopupMenu:
        return QStringLiteral("menu");
    case QAccessible::PageTab:
        return QStringLiteral("tab");
    case QAccessible::Slider:
    case QAccessible::SpinBox:
        return QStringLiteral("slider");
    case QAccessible::Link:
        return QStringLiteral("link");
    case QAccessible::ListItem:
    case QAccessible::TreeItem:
    case QAccessible::Cell:
        return QStringLiteral("item");
    case QAccessible::StaticText:
        return QStringLiteral("label");
    case QAccessible::Dialog:
    case QAccessible::AlertMessage:
        return QStringLiteral("dialog");
    default:
        return QStringLiteral("control");
    }
}

bool isInteractiveAccessibleRole(QAccessible::Role role) {
    switch (role) {
    case QAccessible::PushButton:
    case QAccessible::ButtonDropDown:
    case QAccessible::ButtonMenu:
    case QAccessible::CheckBox:
    case QAccessible::RadioButton:
    case QAccessible::EditableText:
    case QAccessible::ComboBox:
    case QAccessible::MenuItem:
    case QAccessible::PageTab:
    case QAccessible::Slider:
    case QAccessible::SpinBox:
    case QAccessible::Link:
    case QAccessible::ListItem:
    case QAccessible::TreeItem:
    case QAccessible::Cell:
        return true;
    default:
        return false;
    }
}

void sendClickEvents(QWindow *window, const QPointF &scenePos, const QString &action) {
    if (!window) {
        return;
    }
    const QPointF globalPos = window->mapToGlobal(scenePos.toPoint());
    const Qt::MouseButton button =
        (action == QStringLiteral("right_click")) ? Qt::RightButton : Qt::LeftButton;

    QMouseEvent press(QEvent::MouseButtonPress, scenePos, scenePos, globalPos, button, button,
                      Qt::NoModifier);
    QCoreApplication::sendEvent(window, &press);

    QMouseEvent release(QEvent::MouseButtonRelease, scenePos, scenePos, globalPos, button,
                        Qt::NoButton, Qt::NoModifier);
    QCoreApplication::sendEvent(window, &release);

    if (action == QStringLiteral("double_click")) {
        QMouseEvent dbl(QEvent::MouseButtonDblClick, scenePos, scenePos, globalPos, button, button,
                        Qt::NoModifier);
        QCoreApplication::sendEvent(window, &dbl);
        QMouseEvent release2(QEvent::MouseButtonRelease, scenePos, scenePos, globalPos, button,
                             Qt::NoButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &release2);
    }
}

void sendReturnKey(QWindow *window) {
    if (!window) {
        return;
    }
    QKeyEvent press(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier, QStringLiteral("\r"));
    QCoreApplication::sendEvent(window, &press);
    QKeyEvent release(QEvent::KeyRelease, Qt::Key_Return, Qt::NoModifier);
    QCoreApplication::sendEvent(window, &release);
}

#endif // ABERTURA_QT_HAS_GUI

#ifdef ABERTURA_QT_HAS_QUICK

bool hasMethod(const QObject *obj, const char *sig) {
    return obj && obj->metaObject()->indexOfMethod(sig) >= 0;
}

bool hasProperty(const QObject *obj, const char *name) {
    return obj && obj->metaObject()->indexOfProperty(name) >= 0;
}

bool isWritableProperty(const QObject *obj, const char *name) {
    if (!obj) {
        return false;
    }
    const int idx = obj->metaObject()->indexOfProperty(name);
    return idx >= 0 && obj->metaObject()->property(idx).isWritable();
}

QString classNameLower(const QObject *obj) {
    if (!obj) {
        return {};
    }
    return QString::fromLatin1(obj->metaObject()->className()).toLower();
}

QString readStringProp(const QObject *obj, const char *name) {
    if (!hasProperty(obj, name)) {
        return {};
    }
    const QVariant v = obj->property(name);
    return v.isValid() ? v.toString().trimmed() : QString{};
}

QString collectChildText(const QQuickItem *item, int depth = 0) {
    if (!item || !item->isVisible() || depth > 3) {
        return {};
    }
    QStringList parts;
    for (QQuickItem *child : item->childItems()) {
        if (!child || !child->isVisible() || child->opacity() <= 0.01) {
            continue;
        }
        const QString cls = classNameLower(child);
        if (cls.contains(QStringLiteral("text")) || cls.contains(QStringLiteral("label"))) {
            const QString t = readStringProp(child, "text");
            if (!t.isEmpty() && t.size() <= 120) {
                parts.append(t);
            }
        } else if (parts.size() < 2) {
            const QString nested = collectChildText(child, depth + 1);
            if (!nested.isEmpty()) {
                parts.append(nested);
            }
        }
        if (parts.size() >= 3) {
            break;
        }
    }
    return parts.join(QStringLiteral(" · "));
}

struct QuickNodeInfo {
    bool include = false;
    bool interactive = false;
    bool editable = false;
    bool isPassword = false;
    bool hasChecked = false;
    bool checked = false;
    QString role;
    QString label;
    QString value;
    QQuickItem *clickTarget = nullptr;
};

QuickNodeInfo classifyQuickItem(QQuickItem *item, QSet<QQuickItem *> &claimedChildren) {
    QuickNodeInfo info;
    if (!item || !item->isVisible() || item->opacity() <= 0.01) {
        return info;
    }

    const QString cls = classNameLower(item);
    QAccessibleInterface *acc = QAccessible::queryAccessibleInterface(item);

    // 1. Editable text controls (TextInput, TextEdit, TextField, TextArea)
    const bool isTextEdit =
        (cls.contains(QStringLiteral("textinput")) || cls.contains(QStringLiteral("textedit")) ||
         cls.contains(QStringLiteral("textfield")) || cls.contains(QStringLiteral("textarea"))) &&
        isWritableProperty(item, "text");
    if (isTextEdit) {
        const bool readOnly =
            hasProperty(item, "readOnly") ? item->property("readOnly").toBool() : false;
        const int echoMode =
            hasProperty(item, "echoMode") ? item->property("echoMode").toInt() : 0;
        info.isPassword = (echoMode != 0);
        info.editable = !readOnly;
        info.interactive = !readOnly;
        info.include = true;
        info.role = info.isPassword ? QStringLiteral("password") : QStringLiteral("textfield");
        info.label = acc ? acc->text(QAccessible::Name).trimmed() : QString{};
        if (info.label.isEmpty()) {
            info.label = readStringProp(item, "placeholderText");
        }
        if (info.label.isEmpty()) {
            info.label = item->objectName();
        }
        info.value = info.isPassword ? QStringLiteral("[REDACTED]")
                                     : readStringProp(item, "text").left(200);
        info.clickTarget = item;
        return info;
    }

    // 2. Standard QtQuick.Controls buttons / toggles / menu items / comboboxes / sliders
    const bool isAbstractButton =
        cls.contains(QStringLiteral("button")) || cls.contains(QStringLiteral("checkbox")) ||
        cls.contains(QStringLiteral("switch")) || cls.contains(QStringLiteral("menuitem")) ||
        cls.contains(QStringLiteral("tabbutton")) || hasMethod(item, "click()");
    if (isAbstractButton) {
        info.include = true;
        info.interactive = true;
        if (cls.contains(QStringLiteral("checkbox"))) {
            info.role = QStringLiteral("checkbox");
        } else if (cls.contains(QStringLiteral("switch"))) {
            info.role = QStringLiteral("switch");
        } else if (cls.contains(QStringLiteral("radio"))) {
            info.role = QStringLiteral("radio");
        } else if (cls.contains(QStringLiteral("menuitem"))) {
            info.role = QStringLiteral("menuitem");
        } else if (cls.contains(QStringLiteral("tab"))) {
            info.role = QStringLiteral("tab");
        } else {
            info.role = QStringLiteral("button");
        }
        if (hasProperty(item, "checkable") && item->property("checkable").toBool()) {
            info.hasChecked = true;
            info.checked = item->property("checked").toBool();
        }
        info.label = acc ? acc->text(QAccessible::Name).trimmed() : QString{};
        if (info.label.isEmpty()) {
            info.label = readStringProp(item, "text");
        }
        if (info.label.isEmpty()) {
            info.label = readStringProp(item, "displayText");
        }
        if (info.label.isEmpty()) {
            info.label = collectChildText(item);
        }
        if (info.label.isEmpty()) {
            info.label = item->objectName();
        }
        info.clickTarget = item;
        return info;
    }

    if (cls.contains(QStringLiteral("combobox"))) {
        info.include = true;
        info.interactive = true;
        info.role = QStringLiteral("combobox");
        info.label = acc ? acc->text(QAccessible::Name).trimmed() : item->objectName();
        info.value = readStringProp(item, "displayText");
        if (info.value.isEmpty()) {
            info.value = readStringProp(item, "currentText");
        }
        info.clickTarget = item;
        return info;
    }

    if (cls.contains(QStringLiteral("slider")) || cls.contains(QStringLiteral("spinbox"))) {
        info.include = true;
        info.interactive = true;
        info.role = QStringLiteral("slider");
        info.label = acc ? acc->text(QAccessible::Name).trimmed() : item->objectName();
        if (hasProperty(item, "value")) {
            info.value = item->property("value").toString();
        }
        info.clickTarget = item;
        return info;
    }

    // 3. Direct MouseArea child inside a custom QML clickable container (very common in custom QML)
    if (!cls.contains(QStringLiteral("mousearea")) && item->width() >= 8 && item->height() >= 8) {
        QQuickItem *directMouseArea = nullptr;
        for (QQuickItem *child : item->childItems()) {
            if (!child || !child->isVisible() || !child->isEnabled()) {
                continue;
            }
            if (classNameLower(child).contains(QStringLiteral("mousearea")) &&
                child->width() >= item->width() * 0.5 &&
                child->height() >= item->height() * 0.5) {
                directMouseArea = child;
                break;
            }
        }
        if (directMouseArea) {
            // Skip huge background catch-all MouseAreas (e.g., whole-window click dismissers)
            const QQuickWindow *win = item->window();
            const bool isGiantBackground =
                win && item->width() >= win->width() * 0.85 &&
                item->height() >= win->height() * 0.85;
            if (!isGiantBackground) {
                QString lbl = acc ? acc->text(QAccessible::Name).trimmed() : QString{};
                if (lbl.isEmpty()) {
                    lbl = readStringProp(item, "text");
                }
                if (lbl.isEmpty()) {
                    lbl = readStringProp(item, "tip");
                }
                if (lbl.isEmpty()) {
                    lbl = readStringProp(item, "tooltip");
                }
                if (lbl.isEmpty()) {
                    lbl = collectChildText(item);
                }
                if (lbl.isEmpty()) {
                    lbl = item->objectName();
                }
                if (!lbl.isEmpty()) {
                    claimedChildren.insert(directMouseArea);
                    info.include = true;
                    info.interactive = true;
                    info.role = (acc && isInteractiveAccessibleRole(acc->role()))
                                    ? accessibleRoleName(acc->role())
                                    : QStringLiteral("button");
                    info.label = lbl.left(140);
                    info.clickTarget = directMouseArea;
                    return info;
                }
            }
        }
    }

    // 4. Accessible interactive item (e.g., TapHandler / custom QML item with Accessible.role set)
    if (acc && isInteractiveAccessibleRole(acc->role()) && item->width() >= 4 &&
        item->height() >= 4) {
        info.include = true;
        info.interactive = true;
        info.role = accessibleRoleName(acc->role());
        info.label = acc->text(QAccessible::Name).trimmed();
        if (info.label.isEmpty()) {
            info.label = collectChildText(item);
        }
        if (info.label.isEmpty()) {
            info.label = item->objectName();
        }
        info.clickTarget = item;
        return info;
    }

    // 5. Standalone labeled MouseArea (when its parent wasn't claimed)
    if (cls.contains(QStringLiteral("mousearea")) && !claimedChildren.contains(item) &&
        item->width() >= 8 && item->height() >= 8) {
        const QQuickWindow *win = item->window();
        const bool isGiantBackground =
            win && item->width() >= win->width() * 0.85 && item->height() >= win->height() * 0.85;
        if (!isGiantBackground) {
            QString lbl = acc ? acc->text(QAccessible::Name).trimmed() : QString{};
            if (lbl.isEmpty()) {
                lbl = item->objectName();
            }
            if (lbl.isEmpty() && item->parentItem()) {
                lbl = readStringProp(item->parentItem(), "tip");
                if (lbl.isEmpty()) {
                    lbl = readStringProp(item->parentItem(), "text");
                }
            }
            if (!lbl.isEmpty()) {
                info.include = true;
                info.interactive = true;
                info.role = QStringLiteral("button");
                info.label = lbl.left(140);
                info.clickTarget = item;
                return info;
            }
        }
    }

    // 6. Non-interactive visible Text / Label (only emitted when interactive_only=false)
    if ((cls.contains(QStringLiteral("qquicktext")) || cls.contains(QStringLiteral("label"))) &&
        !cls.contains(QStringLiteral("input")) && !cls.contains(QStringLiteral("edit"))) {
        const QString t = readStringProp(item, "text");
        if (!t.isEmpty()) {
            info.include = true;
            info.interactive = false;
            info.role = QStringLiteral("label");
            info.label = t.left(200);
            info.clickTarget = item;
            return info;
        }
    }

    return info;
}

#endif // ABERTURA_QT_HAS_QUICK

} // namespace

UiInspector::UiInspector(AberturaServer *server) : QObject(server) {
    server->addTrait(QStringLiteral("org.abertura.trait.ui.v1"));

    ToolAnnotations readOnly;
    readOnly.readOnly = true;
    readOnly.idempotent = true;

    ToolAnnotations mutating;
    mutating.readOnly = false;

    server->registerTool(
        QStringLiteral("ui_snapshot"),
        QStringLiteral(
            "Inspect the app's live UI controls (buttons, inputs, toggles, menus, labels) "
            "as compact structured JSON with zero screenshots"),
        QJsonObject{
            {QStringLiteral("type"), QStringLiteral("object")},
            {QStringLiteral("properties"),
             QJsonObject{
                 {QStringLiteral("window_index"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("integer")},
                      {QStringLiteral("description"),
                       QStringLiteral(
                           "Visible window index (default: active/topmost window; -1 for all)")}}},
                 {QStringLiteral("interactive_only"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("boolean")},
                      {QStringLiteral("description"),
                       QStringLiteral(
                           "Only return interactive controls like buttons and text fields (default true)")}}},
                 {QStringLiteral("query"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("string")},
                      {QStringLiteral("description"),
                       QStringLiteral("Optional case-insensitive filter on label, value, or role")}}},
                 {QStringLiteral("max_nodes"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("integer")},
                      {QStringLiteral("description"),
                       QStringLiteral("Max controls to return (default 120, max 400)")}}},
             }},
        },
        readOnly,
        [this](const QJsonObject &args) { return snapshot(args); });

    server->registerTool(
        QStringLiteral("ui_trigger"),
        QStringLiteral(
            "Activate a UI control returned by ui_snapshot (click, double_click, right_click, toggle, or focus)"),
        QJsonObject{
            {QStringLiteral("type"), QStringLiteral("object")},
            {QStringLiteral("required"), QJsonArray{QStringLiteral("id")}},
            {QStringLiteral("properties"),
             QJsonObject{
                 {QStringLiteral("id"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("string")},
                      {QStringLiteral("description"),
                       QStringLiteral("Control ID from the latest ui_snapshot (e.g. 'u1')")}}},
                 {QStringLiteral("action"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("string")},
                      {QStringLiteral("enum"),
                       QJsonArray{QStringLiteral("click"), QStringLiteral("double_click"),
                                  QStringLiteral("right_click"), QStringLiteral("toggle"),
                                  QStringLiteral("focus")}},
                      {QStringLiteral("description"),
                       QStringLiteral("Interaction to perform (default 'click')")}}},
             }},
        },
        mutating,
        [this](const QJsonObject &args) { return trigger(args); });

    server->registerTool(
        QStringLiteral("ui_set_text"),
        QStringLiteral(
            "Set or append text in an editable control returned by ui_snapshot, optionally pressing Enter"),
        QJsonObject{
            {QStringLiteral("type"), QStringLiteral("object")},
            {QStringLiteral("required"),
             QJsonArray{QStringLiteral("id"), QStringLiteral("text")}},
            {QStringLiteral("properties"),
             QJsonObject{
                 {QStringLiteral("id"),
                  QJsonObject{
                      {QStringLiteral("type"), QStringLiteral("string")},
                      {QStringLiteral("description"),
                       QStringLiteral("Editable control ID from ui_snapshot")}}},
                 {QStringLiteral("text"),
                  QJsonObject{{QStringLiteral("type"), QStringLiteral("string")}}},
                 {QStringLiteral("append"),
                  QJsonObject{{QStringLiteral("type"), QStringLiteral("boolean")},
                              {QStringLiteral("description"),
                               QStringLiteral("Append to existing text instead of replacing (default false)")}}},
                 {QStringLiteral("submit"),
                  QJsonObject{{QStringLiteral("type"), QStringLiteral("boolean")},
                              {QStringLiteral("description"),
                               QStringLiteral("Press Return/Enter after setting text (default false)")}}},
             }},
        },
        mutating,
        [this](const QJsonObject &args) { return setText(args); });
}

QJsonObject UiInspector::snapshot(const QJsonObject &args) {
#ifndef ABERTURA_QT_HAS_GUI
    Q_UNUSED(args);
    return QJsonObject{
        {QStringLiteral("ok"), false},
        {QStringLiteral("error"),
         QStringLiteral("libabertura-qt was built without Qt6::Gui UI inspection support")},
    };
#else
    if (!qobject_cast<QGuiApplication *>(QCoreApplication::instance())) {
        return QJsonObject{
            {QStringLiteral("ok"), false},
            {QStringLiteral("error"), QStringLiteral("no QGuiApplication active")},
        };
    }

    const bool interactiveOnly = args.value(QStringLiteral("interactive_only")).toBool(true);
    const QString query = args.value(QStringLiteral("query")).toString().trimmed().toLower();
    const int maxNodes = qBound(1, args.value(QStringLiteral("max_nodes")).toInt(120), 400);

    QList<QWindow *> visibleWindows;
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        if (w && w->isVisible()) {
            visibleWindows.append(w);
        }
    }

    QJsonArray windowsJson;
    int defaultWindowIdx = 0;
    for (int i = 0; i < visibleWindows.size(); ++i) {
        QWindow *w = visibleWindows.at(i);
        if (w->isActive()) {
            defaultWindowIdx = i;
        }
        windowsJson.append(QJsonObject{
            {QStringLiteral("index"), i},
            {QStringLiteral("title"), w->title()},
            {QStringLiteral("active"), w->isActive()},
            {QStringLiteral("width"), w->width()},
            {QStringLiteral("height"), w->height()},
        });
    }

    const int requestedIdx = args.contains(QStringLiteral("window_index"))
                                 ? args.value(QStringLiteral("window_index")).toInt(defaultWindowIdx)
                                 : defaultWindowIdx;

    m_nodes.clear();
    ++m_snapshotId;

    QJsonArray nodesJson;
    int totalMatched = 0;
    int nextId = 1;

    auto matchesQuery = [&query](const QString &role, const QString &label, const QString &value,
                                 const QString &objName) {
        if (query.isEmpty()) {
            return true;
        }
        return role.toLower().contains(query) || label.toLower().contains(query) ||
               value.toLower().contains(query) || objName.toLower().contains(query);
    };

    for (int wi = 0; wi < visibleWindows.size(); ++wi) {
        if (requestedIdx >= 0 && wi != requestedIdx) {
            continue;
        }
        QWindow *win = visibleWindows.at(wi);

#ifdef ABERTURA_QT_HAS_QUICK
        if (auto *qwin = qobject_cast<QQuickWindow *>(win)) {
            QSet<QQuickItem *> claimed;
            std::function<void(QQuickItem *)> walkQuick = [&](QQuickItem *item) {
                if (!item || !item->isVisible() || item->opacity() <= 0.01) {
                    return;
                }
                const QuickNodeInfo info = classifyQuickItem(item, claimed);
                if (info.include && (!interactiveOnly || info.interactive)) {
                    const QString objName = item->objectName();
                    if (matchesQuery(info.role, info.label, info.value, objName)) {
                        ++totalMatched;
                        if (nodesJson.size() < maxNodes) {
                            const QString id = QStringLiteral("u%1").arg(nextId++);
                            QQuickItem *target = info.clickTarget ? info.clickTarget : item;
                            const QPointF topLeft = target->mapToScene(QPointF(0, 0));
                            const QRectF rect(topLeft.x(), topLeft.y(), target->width(),
                                              target->height());

                            NodeRef ref;
                            ref.target = target;
                            ref.window = qwin;
                            ref.sceneRect = rect;
                            ref.role = info.role;
                            ref.isQuick = true;
                            ref.isPassword = info.isPassword;
                            m_nodes.insert(id, ref);

                            QJsonObject node{
                                {QStringLiteral("id"), id},
                                {QStringLiteral("window_index"), wi},
                                {QStringLiteral("role"), info.role},
                                {QStringLiteral("enabled"), item->isEnabled()},
                                {QStringLiteral("bounds"),
                                 QJsonArray{qRound(rect.x()), qRound(rect.y()),
                                            qRound(rect.width()), qRound(rect.height())}},
                            };
                            if (!info.label.isEmpty()) {
                                node[QStringLiteral("label")] = info.label;
                            }
                            if (!info.value.isEmpty()) {
                                node[QStringLiteral("value")] = info.value;
                            }
                            if (!objName.isEmpty()) {
                                node[QStringLiteral("object_name")] = objName;
                            }
                            if (info.editable) {
                                node[QStringLiteral("editable")] = true;
                            }
                            if (info.isPassword) {
                                node[QStringLiteral("sensitive")] = true;
                            }
                            if (info.hasChecked) {
                                node[QStringLiteral("checked")] = info.checked;
                            }
                            if (item->hasActiveFocus()) {
                                node[QStringLiteral("focused")] = true;
                            }
                            nodesJson.append(node);
                        }
                    }
                }
                for (QQuickItem *child : item->childItems()) {
                    walkQuick(child);
                }
            };
            if (QQuickItem *root = qwin->contentItem()) {
                walkQuick(root);
            }
            continue;
        }
#endif // ABERTURA_QT_HAS_QUICK

        // Fallback for Qt Widgets / non-Quick QWindow using QAccessible
        QAccessibleInterface *rootAcc = QAccessible::queryAccessibleInterface(win);
        if (!rootAcc) {
            continue;
        }
        std::function<void(QAccessibleInterface *, int)> walkAcc =
            [&](QAccessibleInterface *iface, int depth) {
                if (!iface || !iface->isValid() || depth > 32) {
                    return;
                }
                const QAccessible::State st = iface->state();
                if (st.invisible || st.offscreen) {
                    return;
                }
                const QAccessible::Role r = iface->role();
                const bool interactive = isInteractiveAccessibleRole(r) || st.editable || st.checkable;
                const bool isLabel = (r == QAccessible::StaticText);
                if ((interactive || (!interactiveOnly && isLabel)) &&
                    iface->rect().isValid()) {
                    const QString roleStr =
                        st.passwordEdit ? QStringLiteral("password") : accessibleRoleName(r);
                    const QString label = iface->text(QAccessible::Name).trimmed().left(140);
                    QString value;
                    if (st.passwordEdit) {
                        value = QStringLiteral("[REDACTED]");
                    } else if (r == QAccessible::EditableText || st.editable) {
                        value = iface->text(QAccessible::Value).left(200);
                        if (value.isEmpty() && iface->object()) {
                            const QVariant pt = iface->object()->property("plainText");
                            if (pt.isValid()) {
                                value = pt.toString().left(200);
                            } else {
                                const QVariant tx = iface->object()->property("text");
                                if (tx.isValid()) {
                                    value = tx.toString().left(200);
                                }
                            }
                        }
                    } else if (auto *valIface = iface->valueInterface()) {
                        value = valIface->currentValue().toString();
                    }
                    const QString objName =
                        iface->object() ? iface->object()->objectName() : QString{};
                    if (matchesQuery(roleStr, label, value, objName)) {
                        ++totalMatched;
                        if (nodesJson.size() < maxNodes) {
                            const QString id = QStringLiteral("u%1").arg(nextId++);
                            const QRect globalRect = iface->rect();
                            const QPoint localTopLeft = win->mapFromGlobal(globalRect.topLeft());
                            const QRectF localRect(localTopLeft.x(), localTopLeft.y(),
                                                   globalRect.width(), globalRect.height());
                            NodeRef ref;
                            ref.target = iface->object();
                            ref.window = win;
                            ref.accessibleId = QAccessible::uniqueId(iface);
                            ref.sceneRect = localRect;
                            ref.role = roleStr;
                            ref.isQuick = false;
                            ref.isPassword = st.passwordEdit;
                            m_nodes.insert(id, ref);

                            QJsonObject node{
                                {QStringLiteral("id"), id},
                                {QStringLiteral("window_index"), wi},
                                {QStringLiteral("role"), roleStr},
                                {QStringLiteral("enabled"), !st.disabled},
                                {QStringLiteral("bounds"),
                                 QJsonArray{qRound(localRect.x()), qRound(localRect.y()),
                                            qRound(localRect.width()), qRound(localRect.height())}},
                            };
                            if (!label.isEmpty()) {
                                node[QStringLiteral("label")] = label;
                            }
                            if (!value.isEmpty()) {
                                node[QStringLiteral("value")] = value;
                            }
                            if (!objName.isEmpty()) {
                                node[QStringLiteral("object_name")] = objName;
                            }
                            if (st.editable) {
                                node[QStringLiteral("editable")] = true;
                            }
                            if (st.passwordEdit) {
                                node[QStringLiteral("sensitive")] = true;
                            }
                            if (st.checkable) {
                                node[QStringLiteral("checked")] = bool(st.checked);
                            }
                            if (st.focused) {
                                node[QStringLiteral("focused")] = true;
                            }
                            nodesJson.append(node);
                        }
                    }
                }
                const int count = iface->childCount();
                for (int i = 0; i < count; ++i) {
                    walkAcc(iface->child(i), depth + 1);
                }
            };
        walkAcc(rootAcc, 0);
    }

    return QJsonObject{
        {QStringLiteral("ok"), true},
        {QStringLiteral("snapshot_id"), static_cast<qint64>(m_snapshotId)},
        {QStringLiteral("windows"), windowsJson},
        {QStringLiteral("total_matched"), totalMatched},
        {QStringLiteral("truncated"), totalMatched > nodesJson.size()},
        {QStringLiteral("nodes"), nodesJson},
    };
#endif // ABERTURA_QT_HAS_GUI
}

QJsonObject UiInspector::trigger(const QJsonObject &args) {
#ifndef ABERTURA_QT_HAS_GUI
    Q_UNUSED(args);
    return QJsonObject{{QStringLiteral("ok"), false},
                       {QStringLiteral("error"), QStringLiteral("UI inspector unavailable")}};
#else
    const QString id = args.value(QStringLiteral("id")).toString();
    const QString action =
        args.value(QStringLiteral("action")).toString(QStringLiteral("click")).toLower();

    auto it = m_nodes.find(id);
    if (it == m_nodes.end()) {
        return QJsonObject{
            {QStringLiteral("ok"), false},
            {QStringLiteral("error"),
             QStringLiteral("unknown control id '%1'; call ui_snapshot first").arg(id)},
        };
    }

    const NodeRef ref = it.value();
    if (ref.target.isNull() && ref.accessibleId == 0) {
        return QJsonObject{
            {QStringLiteral("ok"), false},
            {QStringLiteral("error"),
             QStringLiteral("control '%1' no longer exists; call ui_snapshot again").arg(id)},
        };
    }

#ifdef ABERTURA_QT_HAS_QUICK
    if (ref.isQuick) {
        auto *item = qobject_cast<QQuickItem *>(ref.target.data());
        if (!item || !item->isVisible()) {
            return QJsonObject{
                {QStringLiteral("ok"), false},
                {QStringLiteral("error"),
                 QStringLiteral("control '%1' is no longer visible; call ui_snapshot again")
                     .arg(id)},
            };
        }
        if (!item->isEnabled()) {
            return QJsonObject{
                {QStringLiteral("ok"), false},
                {QStringLiteral("error"), QStringLiteral("control '%1' is disabled").arg(id)},
            };
        }

        if (action == QStringLiteral("focus")) {
            item->forceActiveFocus();
            return QJsonObject{{QStringLiteral("ok"), true},
                               {QStringLiteral("id"), id},
                               {QStringLiteral("action"), action},
                               {QStringLiteral("method"), QStringLiteral("forceActiveFocus")}};
        }

        if (action == QStringLiteral("toggle")) {
            if (hasMethod(item, "toggle()")) {
                QMetaObject::invokeMethod(item, "toggle", Qt::DirectConnection);
                return QJsonObject{{QStringLiteral("ok"), true},
                                   {QStringLiteral("id"), id},
                                   {QStringLiteral("action"), action},
                                   {QStringLiteral("method"), QStringLiteral("toggle()")}};
            }
            if (isWritableProperty(item, "checked")) {
                item->setProperty("checked", !item->property("checked").toBool());
                return QJsonObject{{QStringLiteral("ok"), true},
                                   {QStringLiteral("id"), id},
                                   {QStringLiteral("action"), action},
                                   {QStringLiteral("method"), QStringLiteral("checked")}};
            }
        }

        if (action == QStringLiteral("click")) {
            if (hasMethod(item, "click()")) {
                QMetaObject::invokeMethod(item, "click", Qt::DirectConnection);
                return QJsonObject{{QStringLiteral("ok"), true},
                                   {QStringLiteral("id"), id},
                                   {QStringLiteral("action"), action},
                                   {QStringLiteral("method"), QStringLiteral("click()")}};
            }
            if (hasMethod(item, "trigger()")) {
                QMetaObject::invokeMethod(item, "trigger", Qt::DirectConnection);
                return QJsonObject{{QStringLiteral("ok"), true},
                                   {QStringLiteral("id"), id},
                                   {QStringLiteral("action"), action},
                                   {QStringLiteral("method"), QStringLiteral("trigger()")}};
            }
        }

        // Fall back to direct in-process scene mouse event at the item's live center
        QQuickWindow *qwin = item->window();
        if (!qwin) {
            return QJsonObject{{QStringLiteral("ok"), false},
                               {QStringLiteral("error"),
                                QStringLiteral("control '%1' is detached from its window").arg(id)}};
        }
        const QPointF center =
            item->mapToScene(QPointF(item->width() / 2.0, item->height() / 2.0));
        sendClickEvents(qwin, center, action);
        return QJsonObject{{QStringLiteral("ok"), true},
                           {QStringLiteral("id"), id},
                           {QStringLiteral("action"), action},
                           {QStringLiteral("method"), QStringLiteral("mouse_event")}};
    }
#endif // ABERTURA_QT_HAS_QUICK

    // Qt Widgets / QAccessible path
    QAccessibleInterface *acc =
        ref.accessibleId ? QAccessible::accessibleInterface(ref.accessibleId) : nullptr;
    if (!acc && ref.target) {
        acc = QAccessible::queryAccessibleInterface(ref.target.data());
    }

    if (action == QStringLiteral("focus")) {
        if (acc && acc->actionInterface()) {
            acc->actionInterface()->doAction(QAccessibleActionInterface::setFocusAction());
            return QJsonObject{{QStringLiteral("ok"), true},
                               {QStringLiteral("id"), id},
                               {QStringLiteral("action"), action},
                               {QStringLiteral("method"), QStringLiteral("accessible_focus")}};
        }
        if (ref.target && ref.target->metaObject()->indexOfMethod("setFocus()") >= 0) {
            QMetaObject::invokeMethod(ref.target.data(), "setFocus", Qt::DirectConnection);
            return QJsonObject{{QStringLiteral("ok"), true},
                               {QStringLiteral("id"), id},
                               {QStringLiteral("action"), action},
                               {QStringLiteral("method"), QStringLiteral("setFocus()")}};
        }
    }

    if (action == QStringLiteral("click") || action == QStringLiteral("toggle")) {
        if (ref.target) {
            const char *method =
                (action == QStringLiteral("toggle")) ? "toggle()" : "click()";
            if (ref.target->metaObject()->indexOfMethod(method) >= 0) {
                QMetaObject::invokeMethod(
                    ref.target.data(),
                    action == QStringLiteral("toggle") ? "toggle" : "click",
                    Qt::DirectConnection);
                return QJsonObject{{QStringLiteral("ok"), true},
                                   {QStringLiteral("id"), id},
                                   {QStringLiteral("action"), action},
                                   {QStringLiteral("method"), QString::fromLatin1(method)}};
            }
        }
        if (acc && acc->actionInterface()) {
            const QString actName = (action == QStringLiteral("toggle"))
                                        ? QAccessibleActionInterface::toggleAction()
                                        : QAccessibleActionInterface::pressAction();
            acc->actionInterface()->doAction(actName);
            return QJsonObject{{QStringLiteral("ok"), true},
                               {QStringLiteral("id"), id},
                               {QStringLiteral("action"), action},
                               {QStringLiteral("method"), QStringLiteral("accessible_action")}};
        }
    }

    if (ref.window) {
        sendClickEvents(ref.window.data(), ref.sceneRect.center(), action);
        return QJsonObject{{QStringLiteral("ok"), true},
                           {QStringLiteral("id"), id},
                           {QStringLiteral("action"), action},
                           {QStringLiteral("method"), QStringLiteral("mouse_event")}};
    }

    return QJsonObject{{QStringLiteral("ok"), false},
                       {QStringLiteral("error"), QStringLiteral("unable to trigger control")}};
#endif // ABERTURA_QT_HAS_GUI
}

QJsonObject UiInspector::setText(const QJsonObject &args) {
#ifndef ABERTURA_QT_HAS_GUI
    Q_UNUSED(args);
    return QJsonObject{{QStringLiteral("ok"), false},
                       {QStringLiteral("error"), QStringLiteral("UI inspector unavailable")}};
#else
    const QString id = args.value(QStringLiteral("id")).toString();
    const QString text = args.value(QStringLiteral("text")).toString();
    const bool append = args.value(QStringLiteral("append")).toBool(false);
    const bool submit = args.value(QStringLiteral("submit")).toBool(false);

    auto it = m_nodes.find(id);
    if (it == m_nodes.end()) {
        return QJsonObject{
            {QStringLiteral("ok"), false},
            {QStringLiteral("error"),
             QStringLiteral("unknown control id '%1'; call ui_snapshot first").arg(id)},
        };
    }

    const NodeRef ref = it.value();
    if (ref.target.isNull() && ref.accessibleId == 0) {
        return QJsonObject{
            {QStringLiteral("ok"), false},
            {QStringLiteral("error"),
             QStringLiteral("control '%1' no longer exists; call ui_snapshot again").arg(id)},
        };
    }

#ifdef ABERTURA_QT_HAS_QUICK
    if (ref.isQuick) {
        auto *item = qobject_cast<QQuickItem *>(ref.target.data());
        if (!item || !item->isVisible() || !item->isEnabled()) {
            return QJsonObject{
                {QStringLiteral("ok"), false},
                {QStringLiteral("error"),
                 QStringLiteral("control '%1' is not editable or no longer visible").arg(id)},
            };
        }
        if (!isWritableProperty(item, "text")) {
            return QJsonObject{
                {QStringLiteral("ok"), false},
                {QStringLiteral("error"),
                 QStringLiteral("control '%1' does not have a writable text property").arg(id)},
            };
        }
        item->forceActiveFocus();
        const QString nextText = append ? (item->property("text").toString() + text) : text;
        item->setProperty("text", nextText);
        if (isWritableProperty(item, "cursorPosition")) {
            item->setProperty("cursorPosition", nextText.size());
        }
        if (submit && item->window()) {
            sendReturnKey(item->window());
        }
        return QJsonObject{
            {QStringLiteral("ok"), true},
            {QStringLiteral("id"), id},
            {QStringLiteral("length"), nextText.size()},
            {QStringLiteral("submitted"), submit},
        };
    }
#endif // ABERTURA_QT_HAS_QUICK

    // Qt Widgets / QAccessible path
    QObject *obj = ref.target.data();
    if (obj) {
        if (obj->metaObject()->indexOfMethod("setFocus()") >= 0) {
            QMetaObject::invokeMethod(obj, "setFocus", Qt::DirectConnection);
        }
        const int plainIdx = obj->metaObject()->indexOfProperty("plainText");
        if (plainIdx >= 0 && obj->metaObject()->property(plainIdx).isWritable()) {
            const QString nextText = append ? (obj->property("plainText").toString() + text) : text;
            obj->setProperty("plainText", nextText);
            if (submit && ref.window) {
                sendReturnKey(ref.window.data());
            }
            return QJsonObject{
                {QStringLiteral("ok"), true},
                {QStringLiteral("id"), id},
                {QStringLiteral("length"), nextText.size()},
                {QStringLiteral("submitted"), submit},
            };
        }
        const int textIdx = obj->metaObject()->indexOfProperty("text");
        if (textIdx >= 0 && obj->metaObject()->property(textIdx).isWritable()) {
            const QString nextText = append ? (obj->property("text").toString() + text) : text;
            obj->setProperty("text", nextText);
            if (submit && ref.window) {
                sendReturnKey(ref.window.data());
            }
            return QJsonObject{
                {QStringLiteral("ok"), true},
                {QStringLiteral("id"), id},
                {QStringLiteral("length"), nextText.size()},
                {QStringLiteral("submitted"), submit},
            };
        }
    }

    QAccessibleInterface *acc =
        ref.accessibleId ? QAccessible::accessibleInterface(ref.accessibleId) : nullptr;
    if (!acc && obj) {
        acc = QAccessible::queryAccessibleInterface(obj);
    }
    if (acc && acc->editableTextInterface()) {
        auto *edit = acc->editableTextInterface();
        const int curLen = acc->text(QAccessible::Value).size();
        if (append) {
            edit->insertText(curLen, text);
        } else {
            edit->replaceText(0, curLen, text);
        }
        if (submit && ref.window) {
            sendReturnKey(ref.window.data());
        }
        return QJsonObject{
            {QStringLiteral("ok"), true},
            {QStringLiteral("id"), id},
            {QStringLiteral("length"), append ? curLen + text.size() : text.size()},
            {QStringLiteral("submitted"), submit},
        };
    }

    return QJsonObject{
        {QStringLiteral("ok"), false},
        {QStringLiteral("error"), QStringLiteral("control '%1' is not text-editable").arg(id)},
    };
#endif // ABERTURA_QT_HAS_GUI
}

} // namespace abertura
