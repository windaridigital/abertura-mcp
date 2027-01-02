#include "abertura/AberturaServer.h"

#include <QApplication>
#include <QJsonArray>
#include <QJsonObject>
#include <QMainWindow>
#include <QPlainTextEdit>
#include <QTextCursor>

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    app.setApplicationName(QStringLiteral("qt-notepad"));
    app.setDesktopFileName(QStringLiteral("qt-notepad"));

    QMainWindow window;
    window.setWindowTitle(QStringLiteral("Abertura Qt Notepad"));
    window.resize(720, 480);

    auto *editor = new QPlainTextEdit(&window);
    editor->setPlainText(QStringLiteral("Welcome to Abertura!\nAn AI agent can read and edit this document with zero screenshots."));
    window.setCentralWidget(editor);

    abertura::AberturaServer mcp(QStringLiteral("qt-notepad"), QStringLiteral("Qt Notepad"));
    mcp.setDesktopFile(QStringLiteral("qt-notepad.desktop"));
    mcp.addTrait(QStringLiteral("org.abertura.trait.document.v1"));
    mcp.enableUiInspector();

    mcp.setContextProvider([editor]() {
        const QString text = editor->toPlainText();
        const QTextCursor cursor = editor->textCursor();
        return QJsonObject{
            {QStringLiteral("char_count"), text.size()},
            {QStringLiteral("line_count"), editor->document()->blockCount()},
            {QStringLiteral("cursor_line"), cursor.blockNumber() + 1},
            {QStringLiteral("cursor_column"), cursor.positionInBlock() + 1},
            {QStringLiteral("selected_text"), cursor.selectedText()},
            {QStringLiteral("preview"), text.left(240)},
        };
    });

    mcp.registerTool(
        QStringLiteral("get_content"),
        QStringLiteral("Return the full document text and cursor position"),
        QJsonObject{{QStringLiteral("type"), QStringLiteral("object")}},
        abertura::ToolAnnotations{.readOnly = true, .idempotent = true},
        [editor](const QJsonObject &) {
            return QJsonObject{
                {QStringLiteral("content"), editor->toPlainText()},
                {QStringLiteral("line_count"), editor->document()->blockCount()},
            };
        });

    mcp.registerTool(
        QStringLiteral("insert_text"),
        QStringLiteral("Insert text at the current cursor position (or end of document)"),
        QJsonObject{
            {QStringLiteral("type"), QStringLiteral("object")},
            {QStringLiteral("required"), QJsonArray{QStringLiteral("text")}},
            {QStringLiteral("properties"),
             QJsonObject{
                 {QStringLiteral("text"),
                  QJsonObject{{QStringLiteral("type"), QStringLiteral("string")}}},
                 {QStringLiteral("at_end"),
                  QJsonObject{{QStringLiteral("type"), QStringLiteral("boolean")}}},
             }},
        },
        abertura::ToolAnnotations{.readOnly = false},
        [editor](const QJsonObject &args) {
            QTextCursor cursor = editor->textCursor();
            if (args.value(QStringLiteral("at_end")).toBool(false)) {
                cursor.movePosition(QTextCursor::End);
            }
            cursor.insertText(args.value(QStringLiteral("text")).toString());
            editor->setTextCursor(cursor);
            return QJsonObject{
                {QStringLiteral("ok"), true},
                {QStringLiteral("char_count"), editor->toPlainText().size()},
            };
        });

    mcp.registerTool(
        QStringLiteral("clear_document"),
        QStringLiteral("Erase the entire document (destructive)"),
        QJsonObject{{QStringLiteral("type"), QStringLiteral("object")}},
        abertura::ToolAnnotations{.readOnly = false, .destructive = true},
        [editor](const QJsonObject &) {
            editor->clear();
            return QJsonObject{{QStringLiteral("ok"), true}};
        });

    mcp.start();
    window.show();
    return app.exec();
}
