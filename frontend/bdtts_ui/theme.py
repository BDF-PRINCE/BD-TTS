"""One dark design system for the whole Qt frontend.

The stylesheet is built once at startup and handed to QApplication. Widgets use
object names and dynamic properties, never per-widget inline styles, so a theme
change does not walk the widget tree. Icons are painted into a cache the same
way: the navigation redraws cached QIcons instead of rasterising glyphs during a
resize.
"""

from __future__ import annotations

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import (
    QColor,
    QFont,
    QIcon,
    QPainter,
    QPainterPath,
    QPalette,
    QPen,
    QPixmap,
)
from PySide6.QtWidgets import QApplication

TOKENS: dict[str, str] = {
    "bg": "#1e1e2e",
    "sidebar": "#181825",
    "surface": "#313244",
    "surface_alt": "#292a3a",
    "surface_deep": "#232334",
    "border": "#45475a",
    "border_soft": "#313244",
    "text": "#cdd6f4",
    "muted": "#a6adc8",
    "faint": "#6c7086",
    "accent": "#89b4fa",
    "accent_hover": "#a5c4fb",
    "accent_deep": "#243a57",
    "green": "#a6e3a1",
    "yellow": "#f9e2af",
    "red": "#f38ba8",
    "on_accent": "#11111b",
    "track": "#1e1e2e",
    "hover": "#3b3d54",
    "selected": "#2d3f58",
}

SPACE_1 = 8
SPACE_2 = 16
SPACE_3 = 24
RADIUS = 8
RADIUS_LG = 12

_QSS = """
* {
    font-family: "Segoe UI", "Inter", sans-serif;
    outline: none;
}
QMainWindow, QWidget#AppRoot {
    background: @bg;
    color: @text;
}
QStackedWidget, QScrollArea, QScrollArea > QWidget > QWidget {
    background: transparent;
}
QWidget {
    color: @text;
    font-size: 13px;
}
QLabel {
    background: transparent;
}
QLabel#PageTitle {
    font-size: 27px;
    font-weight: 600;
    color: @text;
}
QLabel#PageSubtitle {
    font-size: 13px;
    color: @muted;
}
QLabel#PageKicker {
    font-size: 11px;
    font-weight: 600;
    color: @accent;
}
QLabel#Brand {
    font-size: 19px;
    font-weight: 700;
    color: @text;
}
QLabel#BrandSub {
    font-size: 11px;
    color: @faint;
}
QLabel#CardTitle {
    font-size: 14px;
    font-weight: 600;
    color: @text;
}
QLabel#CardSubtitle, QLabel#Muted, QLabel[muted="true"] {
    color: @muted;
    font-size: 12px;
}
QLabel#Kicker {
    font-size: 10px;
    font-weight: 600;
    color: @faint;
}
QLabel#HeroNumber {
    font-size: 38px;
    font-weight: 700;
    color: @text;
}
QLabel#TileValue {
    font-size: 24px;
    font-weight: 700;
    color: @text;
}
QLabel#TileLabel {
    font-size: 10px;
    font-weight: 600;
    color: @faint;
}
QLabel#TileDetail {
    font-size: 11px;
    color: @muted;
}
QLabel#FieldLabel {
    font-size: 11px;
    font-weight: 600;
    color: @muted;
}
QLabel#EmptyState {
    font-size: 13px;
    color: @muted;
    padding: 24px;
}
QLabel#ProgressMeta {
    font-size: 13px;
    font-weight: 600;
    color: @text;
}
QLabel#OutputPath {
    font-family: "Cascadia Mono", "Consolas", monospace;
    font-size: 11px;
    color: @muted;
}
QLabel#ErrorText {
    color: @red;
    font-size: 12px;
}
QLabel#SuccessText {
    color: @green;
    font-size: 12px;
}
QLabel#StatusLabel {
    font-size: 12px;
    font-weight: 600;
    color: @text;
}
QLabel#StatusDetail {
    font-size: 11px;
    color: @faint;
}
QLabel#MetricText {
    font-size: 11px;
    color: @muted;
}
QLabel#MetricValue {
    font-family: "Cascadia Mono", "Consolas", monospace;
    font-size: 12px;
    font-weight: 600;
    color: @text;
}
QLabel#Timecode {
    font-family: "Cascadia Mono", "Consolas", monospace;
    font-size: 12px;
    color: @muted;
}
QLabel#CueCount {
    font-size: 11px;
    color: @muted;
    background: @surface_deep;
    border: 1px solid @border;
    border-radius: 9px;
    padding: 2px 8px;
}
QLabel[tone="ready"] {
    color: @green;
}
QLabel[tone="processing"] {
    color: @yellow;
}
QLabel[tone="error"] {
    color: @red;
}
QLabel[tone="accent"] {
    color: @accent;
}
QFrame#Sidebar {
    background: @sidebar;
    border-right: 1px solid @border_soft;
}
QFrame#Logo {
    background: @accent_deep;
    border: 1px solid @border;
    border-radius: 10px;
}
QFrame#Card {
    background: @surface;
    border: 1px solid @border;
    border-radius: @radius_lg;
}
QFrame#InsetCard {
    background: @surface_alt;
    border: 1px solid @border;
    border-radius: @radius;
}
QFrame#StatusBar {
    background: @sidebar;
    border-top: 1px solid @border;
}
QFrame#StatTile {
    background: @surface_alt;
    border: 1px solid @border;
    border-radius: @radius;
}
QFrame#Divider {
    background: @border;
    border: none;
    max-height: 1px;
    min-height: 1px;
}
QFrame#VDivider {
    background: @border;
    border: none;
    max-width: 1px;
    min-width: 1px;
}
QFrame#InlineEditor {
    background: @selected;
    border: 1px solid @accent;
    border-radius: 6px;
}
QLineEdit#InlineTime {
    font-family: "Cascadia Mono", "Consolas", monospace;
    font-size: 11px;
    padding: 5px 6px;
}
QListView#CueList {
    background: @track;
    border: 1px solid @border;
    border-radius: @radius;
    padding: 4px;
}
QPushButton#TransportButton {
    background: @surface_alt;
    border: 1px solid @border;
    border-radius: 16px;
    min-width: 32px;
    max-width: 32px;
    min-height: 32px;
    max-height: 32px;
    padding: 0;
}
QPushButton#TransportButton:hover {
    background: @hover;
    border-color: @accent;
}
QToolButton#NavButton {
    background: transparent;
    color: @muted;
    border: 1px solid transparent;
    border-radius: @radius;
    padding: 10px 12px;
    text-align: left;
    font-size: 13px;
    font-weight: 500;
}
QToolButton#NavButton:hover {
    background: @surface_alt;
    color: @text;
}
QToolButton#NavButton:checked {
    background: @surface;
    color: @text;
    border: 1px solid @border;
}
QToolButton#NavButton:checked:pressed {
    background: @surface;
}
QToolButton#IconButton {
    background: transparent;
    border: 1px solid transparent;
    border-radius: @radius;
    padding: 5px;
}
QToolButton#IconButton:hover {
    background: @hover;
    border-color: @border;
}
QPushButton {
    background: @surface_alt;
    color: @text;
    border: 1px solid @border;
    border-radius: @radius;
    padding: 8px 14px;
    min-height: 20px;
    font-weight: 500;
}
QPushButton:hover {
    background: @hover;
    border-color: @faint;
}
QPushButton:pressed {
    background: @surface_deep;
}
QPushButton:disabled {
    color: @faint;
    background: @surface_alt;
    border-color: @border_soft;
}
QPushButton[variant="primary"] {
    background: @accent;
    color: @on_accent;
    border: 1px solid @accent;
    font-weight: 700;
}
QPushButton[variant="primary"]:hover {
    background: @accent_hover;
    border-color: @accent_hover;
}
QPushButton[variant="primary"]:disabled {
    background: @accent_deep;
    border-color: @accent_deep;
    color: @faint;
}
QPushButton[variant="ghost"] {
    background: transparent;
    border-color: transparent;
    color: @muted;
}
QPushButton[variant="ghost"]:hover {
    background: @surface_alt;
    color: @text;
    border-color: @border;
}
QPushButton[variant="danger"] {
    color: @red;
    border-color: @border;
}
QPushButton[variant="danger"]:hover {
    background: #3d2c3a;
    border-color: @red;
}
QLineEdit, QPlainTextEdit, QComboBox, QSpinBox, QDoubleSpinBox {
    background: @track;
    color: @text;
    border: 1px solid @border;
    border-radius: @radius;
    padding: 5px 10px;
    selection-background-color: @accent;
    selection-color: @on_accent;
}
QLineEdit:focus, QPlainTextEdit:focus, QComboBox:focus, QSpinBox:focus, QDoubleSpinBox:focus {
    border: 1px solid @accent;
}
QLineEdit:disabled, QComboBox:disabled {
    color: @faint;
}
QPlainTextEdit {
    padding: 12px;
    font-size: 13px;
}
QComboBox {
    min-height: 22px;
}
QComboBox:hover {
    border-color: @faint;
}
QComboBox QAbstractItemView {
    background: @surface;
    color: @text;
    border: 1px solid @border;
    border-radius: @radius;
    padding: 4px;
    selection-background-color: @selected;
    selection-color: @text;
    outline: none;
}
QCheckBox {
    spacing: 8px;
    color: @muted;
}
QSlider::groove:horizontal {
    height: 4px;
    background: @track;
    border-radius: 2px;
}
QSlider::sub-page:horizontal {
    background: @accent;
    border-radius: 2px;
}
QSlider::handle:horizontal {
    width: 14px;
    height: 14px;
    margin: -6px 0;
    background: @text;
    border: 3px solid @accent;
    border-radius: 8px;
}
QProgressBar {
    background: @track;
    border: none;
    border-radius: 5px;
    min-height: 10px;
    max-height: 10px;
    text-align: center;
}
QProgressBar::chunk {
    background: @accent;
    border-radius: 5px;
}
QListView, QTableView, QTreeView {
    background: transparent;
    border: none;
    color: @text;
    selection-background-color: transparent;
    selection-color: @text;
    alternate-background-color: transparent;
    outline: none;
}
QListView::item, QTableView::item {
    border: none;
    padding: 0;
}
QHeaderView::section {
    background: transparent;
    color: @faint;
    border: none;
    border-bottom: 1px solid @border;
    padding: 7px 10px;
    font-size: 10px;
    font-weight: 600;
}
QTableView {
    gridline-color: transparent;
    border: 1px solid @border;
    border-radius: @radius;
}
QTableView::item:selected {
    background: @selected;
}
QScrollBar:vertical {
    background: transparent;
    width: 10px;
    margin: 2px;
}
QScrollBar::handle:vertical {
    background: @border;
    min-height: 28px;
    border-radius: 4px;
}
QScrollBar::handle:vertical:hover {
    background: @faint;
}
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical {
    height: 0px;
    background: transparent;
}
QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical {
    background: transparent;
}
QScrollBar:horizontal {
    background: transparent;
    height: 10px;
    margin: 2px;
}
QScrollBar::handle:horizontal {
    background: @border;
    min-width: 28px;
    border-radius: 4px;
}
QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal {
    width: 0px;
    background: transparent;
}
QSplitter::handle {
    background: transparent;
}
QSplitter::handle:vertical {
    height: 12px;
}
QSplitter::handle:hover {
    background: @border_soft;
}
QToolTip {
    background: @surface;
    color: @text;
    border: 1px solid @border;
    border-radius: 6px;
    padding: 6px 8px;
}
QMenu {
    background: @surface;
    color: @text;
    border: 1px solid @border;
    border-radius: @radius;
    padding: 4px;
}
QMenu::item {
    padding: 6px 18px;
    border-radius: 4px;
}
QMenu::item:selected {
    background: @selected;
}
QFileDialog QWidget {
    background: @bg;
}
"""


def _resolved_stylesheet() -> str:
    style = _QSS
    values = dict(TOKENS)
    values["radius"] = str(RADIUS)
    values["radius_lg"] = str(RADIUS_LG)
    # Longest first: @surface_alt must be resolved before @surface so a token
    # never leaves a dangling suffix in the stylesheet.
    for name in sorted(values, key=len, reverse=True):
        style = style.replace(f"@{name}", values[name])
    return style


class Theme:
    """Cached stylesheet and colour accessors."""

    _stylesheet: str | None = None

    @classmethod
    def qss(cls) -> str:
        if cls._stylesheet is None:
            cls._stylesheet = _resolved_stylesheet()
        return cls._stylesheet

    @staticmethod
    def color(name: str) -> QColor:
        return QColor(TOKENS[name])


def apply_theme(app: QApplication) -> None:
    app.setStyle("Fusion")
    palette = QPalette()
    palette.setColor(QPalette.ColorRole.Window, Theme.color("bg"))
    palette.setColor(QPalette.ColorRole.WindowText, Theme.color("text"))
    palette.setColor(QPalette.ColorRole.Base, Theme.color("track"))
    palette.setColor(QPalette.ColorRole.AlternateBase, Theme.color("surface_alt"))
    palette.setColor(QPalette.ColorRole.Text, Theme.color("text"))
    palette.setColor(QPalette.ColorRole.Button, Theme.color("surface"))
    palette.setColor(QPalette.ColorRole.ButtonText, Theme.color("text"))
    palette.setColor(QPalette.ColorRole.Highlight, Theme.color("accent"))
    palette.setColor(QPalette.ColorRole.HighlightedText, Theme.color("on_accent"))
    palette.setColor(QPalette.ColorRole.ToolTipBase, Theme.color("surface"))
    palette.setColor(QPalette.ColorRole.ToolTipText, Theme.color("text"))
    app.setPalette(palette)
    app.setFont(QFont("Segoe UI", 10))
    app.setStyleSheet(Theme.qss())


class IconCache:
    """Paints small line icons once and keeps the QIcons alive."""

    _cache: dict[tuple[str, str, int], QIcon] = {}

    @classmethod
    def icon(cls, name: str, color: str | None = None, size: int = 18) -> QIcon:
        color = color or TOKENS["muted"]
        key = (name, color, size)
        cached = cls._cache.get(key)
        if cached is not None:
            return cached
        icon = QIcon(cls._pixmap(name, QColor(color), size))
        cls._cache[key] = icon
        return icon

    @staticmethod
    def _pixmap(name: str, color: QColor, size: int) -> QPixmap:
        dpr = 2.0
        pixmap = QPixmap(int(size * dpr), int(size * dpr))
        pixmap.fill(Qt.GlobalColor.transparent)
        pixmap.setDevicePixelRatio(dpr)
        painter = QPainter(pixmap)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.scale(size / 20.0, size / 20.0)
        pen = QPen(color, 1.7, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap, Qt.PenJoinStyle.RoundJoin)
        painter.setPen(pen)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        path = QPainterPath()
        if name == "generator":
            for x, low, high in ((4, 8, 13), (7, 4, 17), (10, 6, 14), (13, 3, 18), (16, 7, 13)):
                painter.drawLine(QPointF(x, low), QPointF(x, high))
        elif name == "captions":
            painter.drawRoundedRect(QRectF(3, 5, 14, 11), 2.2, 2.2)
            painter.drawLine(QPointF(6, 9), QPointF(14, 9))
            painter.drawLine(QPointF(6, 12), QPointF(11.5, 12))
        elif name == "queue":
            for y in (6, 10.5, 15):
                painter.drawEllipse(QPointF(4.5, y), 1.1, 1.1)
                painter.drawLine(QPointF(8.5, y), QPointF(17, y))
        elif name == "benchmark":
            painter.drawLine(QPointF(3, 17), QPointF(18, 17))
            painter.drawLine(QPointF(6, 17), QPointF(6, 11))
            painter.drawLine(QPointF(11, 17), QPointF(11, 7))
            painter.drawLine(QPointF(16, 17), QPointF(16, 4))
        elif name == "play":
            painter.setBrush(color)
            painter.setPen(Qt.PenStyle.NoPen)
            path.moveTo(6, 4)
            path.lineTo(16, 10)
            path.lineTo(6, 16)
            path.closeSubpath()
            painter.drawPath(path)
        elif name == "pause":
            painter.setBrush(color)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.drawRoundedRect(QRectF(5.5, 4, 3.5, 12), 1, 1)
            painter.drawRoundedRect(QRectF(11.5, 4, 3.5, 12), 1, 1)
        elif name == "stop":
            painter.setBrush(color)
            painter.setPen(Qt.PenStyle.NoPen)
            painter.drawRoundedRect(QRectF(5, 5, 10, 10), 1.5, 1.5)
        elif name == "folder":
            path.moveTo(3, 6)
            path.lineTo(8, 6)
            path.lineTo(10, 8)
            path.lineTo(17, 8)
            path.lineTo(17, 16)
            path.lineTo(3, 16)
            path.closeSubpath()
            painter.drawPath(path)
        elif name == "refresh":
            painter.drawArc(QRectF(4, 4, 12, 12), 30 * 16, 280 * 16)
            path.moveTo(15.2, 3.6)
            path.lineTo(16.2, 8.2)
            path.lineTo(11.6, 7.2)
            painter.drawPath(path)
        elif name == "download":
            painter.drawLine(QPointF(10, 3), QPointF(10, 13))
            path.moveTo(6, 9)
            path.lineTo(10, 13)
            path.lineTo(14, 9)
            painter.drawPath(path)
            painter.drawLine(QPointF(4, 16.5), QPointF(16, 16.5))
        elif name == "plus":
            painter.drawLine(QPointF(10, 4), QPointF(10, 16))
            painter.drawLine(QPointF(4, 10), QPointF(16, 10))
        elif name == "trash":
            painter.drawLine(QPointF(5, 6), QPointF(15, 6))
            painter.drawLine(QPointF(8, 6), QPointF(8.5, 3.5))
            painter.drawLine(QPointF(12, 6), QPointF(11.5, 3.5))
            path.moveTo(6, 6)
            path.lineTo(7, 17)
            path.lineTo(13, 17)
            path.lineTo(14, 6)
            painter.drawPath(path)
        elif name == "chevron":
            path.moveTo(6, 8)
            path.lineTo(10, 12)
            path.lineTo(14, 8)
            painter.drawPath(path)
        elif name == "export":
            painter.drawLine(QPointF(4, 16), QPointF(16, 16))
            painter.drawLine(QPointF(10, 13), QPointF(10, 4))
            path.moveTo(6, 8)
            path.lineTo(10, 4)
            path.lineTo(14, 8)
            painter.drawPath(path)
        elif name == "spark":
            path.moveTo(3, 14)
            path.lineTo(7, 9)
            path.lineTo(11, 12)
            path.lineTo(16, 5)
            painter.drawPath(path)
        else:
            painter.drawEllipse(QRectF(5, 5, 10, 10))
        painter.end()
        return pixmap


def contrast_text() -> str:
    return TOKENS["on_accent"]
