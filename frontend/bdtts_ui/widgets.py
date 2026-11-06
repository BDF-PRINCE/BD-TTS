"""Cached, layout-driven widgets shared by every page."""

from __future__ import annotations

from typing import Any, Iterable

from PySide6.QtCore import QPointF, QRect, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import (
    QColor,
    QFont,
    QFontMetrics,
    QIcon,
    QLinearGradient,
    QMouseEvent,
    QPainter,
    QPainterPath,
    QPen,
    QPixmap,
)
from PySide6.QtWidgets import (
    QAbstractItemView,
    QFrame,
    QHBoxLayout,
    QLabel,
    QLayout,
    QLineEdit,
    QListView,
    QProgressBar,
    QPushButton,
    QSizePolicy,
    QStyle,
    QStyledItemDelegate,
    QStyleOptionViewItem,
    QToolButton,
    QVBoxLayout,
    QWidget,
)

from . import theme
from .models import CaptionListModel, Cue, format_clock, format_timecode, parse_timecode

SPACING = theme.SPACE_1
PADDING = theme.SPACE_2


def text_label(
    text: str,
    object_name: str | None = None,
    *,
    wrap: bool = False,
    tone: str | None = None,
) -> QLabel:
    label = QLabel(text)
    if object_name:
        label.setObjectName(object_name)
    label.setWordWrap(wrap)
    if tone:
        label.setProperty("tone", tone)
    return label


def vertical_rule(height: int = 16) -> QFrame:
    rule = QFrame()
    rule.setObjectName("VDivider")
    rule.setFixedSize(1, height)
    return rule


def horizontal_rule() -> QFrame:
    rule = QFrame()
    rule.setObjectName("Divider")
    rule.setFixedHeight(1)
    return rule


def set_tone(widget: QWidget, tone: str) -> None:
    """Repolishes a dynamic property only when the value actually changes."""
    if widget.property("tone") == tone:
        return
    widget.setProperty("tone", tone)
    style = widget.style()
    style.unpolish(widget)
    style.polish(widget)
    widget.update()


class Card(QFrame):
    """A QSS card with one padded vertical layout and an optional header."""

    def __init__(
        self,
        title: str = "",
        subtitle: str = "",
        parent: QWidget | None = None,
        *,
        padding: int = PADDING,
        spacing: int = SPACING,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("Card")
        self.root = QVBoxLayout(self)
        self.root.setContentsMargins(padding, padding, padding, padding)
        self.root.setSpacing(spacing)
        self._actions = QHBoxLayout()
        self._actions.setSpacing(8)
        self._actions.setContentsMargins(0, 0, 0, 0)
        self.title_label: QLabel | None = None
        if title:
            header = QHBoxLayout()
            header.setContentsMargins(0, 0, 0, 0)
            header.setSpacing(8)
            titles = QVBoxLayout()
            titles.setContentsMargins(0, 0, 0, 0)
            titles.setSpacing(2)
            self.title_label = text_label(title, "CardTitle")
            titles.addWidget(self.title_label)
            if subtitle:
                self.subtitle_label = text_label(subtitle, "CardSubtitle", wrap=True)
                titles.addWidget(self.subtitle_label)
            header.addLayout(titles, 1)
            self._actions.addStretch(1)
            header.addLayout(self._actions)
            self.root.addLayout(header)
        self.body = QVBoxLayout()
        self.body.setContentsMargins(0, 0, 0, 0)
        self.body.setSpacing(12)
        self.root.addLayout(self.body, 1)

    def add_action(self, widget: QWidget) -> QWidget:
        self._actions.addWidget(widget, 0, Qt.AlignmentFlag.AlignVCenter)
        return widget

    def add_body(self, widget: QWidget, stretch: int = 0) -> QWidget:
        self.body.addWidget(widget, stretch)
        return widget

    def enforce_content_minimum(self) -> None:
        """Stop a form card being squeezed below its controls' native height.

        Stretchable cards (the script editor and queue table) deliberately do
        not call this: their child views are designed to shrink, while the form
        controls in Settings/Add scripts must keep their full input height.
        """
        self.root.setSizeConstraint(QLayout.SizeConstraint.SetMinimumSize)
        self.updateGeometry()


class PageHeader(QWidget):
    def __init__(self, title: str, subtitle: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.row = QHBoxLayout(self)
        self.row.setContentsMargins(0, 0, 0, 0)
        self.row.setSpacing(16)
        titles = QVBoxLayout()
        titles.setContentsMargins(0, 0, 0, 0)
        titles.setSpacing(4)
        titles.addWidget(text_label(title, "PageTitle"))
        titles.addWidget(text_label(subtitle, "PageSubtitle", wrap=True))
        self.row.addLayout(titles, 1)
        self.actions = QHBoxLayout()
        self.actions.setContentsMargins(0, 0, 0, 0)
        self.actions.setSpacing(8)
        self.actions.setAlignment(Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignRight)
        self.row.addLayout(self.actions, 0)

    def add_action(self, widget: QWidget) -> QWidget:
        self.actions.addWidget(widget)
        return widget


class IconButton(QToolButton):
    def __init__(
        self,
        icon_name: str,
        tooltip: str,
        parent: QWidget | None = None,
        *,
        color: str | None = None,
        size: int = 18,
        button_size: int = 32,
    ) -> None:
        super().__init__(parent)
        self.setObjectName("IconButton")
        self.setIcon(theme.IconCache.icon(icon_name, color, size))
        self.setIconSize(QSize(size, size))
        self.setFixedSize(button_size, button_size)
        self.setToolTip(tooltip)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)


class StatusDot(QWidget):
    _COLORS = {
        "ready": theme.TOKENS["green"],
        "processing": theme.TOKENS["yellow"],
        "error": theme.TOKENS["red"],
        "offline": theme.TOKENS["faint"],
    }

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setFixedSize(12, 12)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self._tone = "offline"

    @property
    def tone(self) -> str:
        return self._tone

    def set_tone(self, tone: str) -> None:
        if tone == self._tone:
            return
        self._tone = tone
        self.update()

    def paintEvent(self, _event) -> None:  # noqa: N802
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        base = QColor(self._COLORS.get(self._tone, self._COLORS["offline"]))
        halo = QColor(base)
        halo.setAlpha(46)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(halo)
        painter.drawEllipse(QRectF(0, 0, 12, 12))
        painter.setBrush(base)
        painter.drawEllipse(QRectF(2.5, 2.5, 7, 7))
        painter.end()


class GlobalStatusBar(QFrame):
    """Fixed bottom bar: status left, system metrics dead centre, engine right."""

    restart_requested = Signal()

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("StatusBar")
        self.setFixedHeight(56)
        self.setSizePolicy(self.sizePolicy().horizontalPolicy(), self.sizePolicy().verticalPolicy())

        grid = self._layout = QHBoxLayout(self)
        grid.setContentsMargins(16, 0, 16, 0)
        grid.setSpacing(16)

        left = QWidget()
        left_row = QHBoxLayout(left)
        left_row.setContentsMargins(0, 0, 0, 0)
        left_row.setSpacing(8)
        left_row.setAlignment(Qt.AlignmentFlag.AlignVCenter)
        self.dot = StatusDot()
        self.status_label = text_label("Starting engine", "StatusLabel")
        self.status_label.setAlignment(Qt.AlignmentFlag.AlignVCenter)
        self.version_label = text_label("v0.4.0 · PySide6", "StatusDetail")
        self.version_label.setAlignment(Qt.AlignmentFlag.AlignVCenter)
        self.kokoro_label = text_label("Kokoro", "StatusLabel")
        left_row.addWidget(self.dot, 0, Qt.AlignmentFlag.AlignVCenter)
        left_row.addWidget(self.kokoro_label, 0, Qt.AlignmentFlag.AlignVCenter)
        left_row.addWidget(vertical_rule(14), 0, Qt.AlignmentFlag.AlignVCenter)
        left_row.addWidget(self.status_label, 0, Qt.AlignmentFlag.AlignVCenter)
        left_row.addWidget(vertical_rule(14), 0, Qt.AlignmentFlag.AlignVCenter)
        left_row.addWidget(self.version_label, 0, Qt.AlignmentFlag.AlignVCenter)
        grid.addWidget(left, 1, Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter)

        center = QWidget()
        center_row = QHBoxLayout(center)
        center_row.setContentsMargins(0, 0, 0, 0)
        center_row.setSpacing(8)
        center_row.setAlignment(Qt.AlignmentFlag.AlignCenter)
        center_row.addWidget(text_label("CPU", "MetricText"), 0, Qt.AlignmentFlag.AlignVCenter)
        self.cpu_value = text_label("—", "MetricValue")
        self.cpu_value.setMinimumWidth(44)
        self.cpu_value.setAlignment(Qt.AlignmentFlag.AlignCenter)
        center_row.addWidget(self.cpu_value, 0, Qt.AlignmentFlag.AlignVCenter)
        center_row.addWidget(vertical_rule(14), 0, Qt.AlignmentFlag.AlignVCenter)
        center_row.addWidget(text_label("MEM", "MetricText"), 0, Qt.AlignmentFlag.AlignVCenter)
        self.memory_value = text_label("—", "MetricValue")
        self.memory_value.setMinimumWidth(76)
        self.memory_value.setAlignment(Qt.AlignmentFlag.AlignCenter)
        center_row.addWidget(self.memory_value, 0, Qt.AlignmentFlag.AlignVCenter)
        self.center_widget = center
        self.center_widget.setSizePolicy(
            QSizePolicy.Policy.Maximum, QSizePolicy.Policy.Preferred
        )
        self.center_widget.setFixedWidth(max(244, self.center_widget.sizeHint().width()))
        center.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Preferred)
        left.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        left.setMinimumWidth(0)
        grid.addWidget(center, 0, Qt.AlignmentFlag.AlignCenter)

        right = QWidget()
        right_row = QHBoxLayout(right)
        right_row.setContentsMargins(0, 0, 0, 0)
        right_row.setSpacing(8)
        right_row.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        self.engine_detail = text_label("LOCAL ENGINE", "Kicker")
        self.engine_detail.setAlignment(Qt.AlignmentFlag.AlignVCenter)
        self.restart_button = IconButton("refresh", "Restart the local engine", size=15, button_size=30)
        self.restart_button.clicked.connect(self.restart_requested)
        right_row.addWidget(self.engine_detail, 0, Qt.AlignmentFlag.AlignVCenter)
        right_row.addWidget(self.restart_button, 0, Qt.AlignmentFlag.AlignVCenter)
        # The side cells ignore their own hint and share the remaining width
        # equally, so the metrics cell is always at the exact horizontal centre.
        right.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        right.setMinimumWidth(0)
        grid.addWidget(right, 1, Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)

        self._dot_timer = QTimer(self)
        self._dot_timer.setInterval(900)
        self._dot_timer.timeout.connect(self._pulse_processing)
        self.set_status("offline", "Starting engine…")

    @property
    def status_text(self) -> str:
        return self.status_label.text()

    def set_status(self, tone: str, text: str, version: str | None = None) -> None:
        if version:
            self.version_label.setText(f"v{version} · PySide6")
        self.dot.set_tone(tone)
        self.status_label.setText(text)
        self.status_label.setProperty("tone", tone)
        style = self.status_label.style()
        style.unpolish(self.status_label)
        style.polish(self.status_label)
        self.status_label.update()
        if tone == "processing" and not self._dot_timer.isActive():
            self._dot_timer.start()
        elif tone != "processing":
            self._dot_timer.stop()

    def _pulse_processing(self) -> None:
        # Repaint the 12 px halo only; no layout work and no text relayout.
        self.dot.update()

    def set_metrics(self, cpu: float | None, used_gb: float | None, total_gb: float | None) -> None:
        self.cpu_value.setText("—" if cpu is None else f"{cpu:.0f}%")
        if used_gb is None or total_gb is None or total_gb <= 0:
            self.memory_value.setText("—")
            self.memory_value.setToolTip("")
        else:
            percent = used_gb / total_gb * 100.0
            self.memory_value.setText(f"{used_gb:.1f} GB")
            self.memory_value.setToolTip(
                f"{percent:.0f}% of {total_gb:.1f} GB system memory in use"
            )

    def set_engine_version(self, version: str) -> None:
        self.version_label.setText(f"v{version} · PySide6")

    def set_engine_detail(self, text: str) -> None:
        self.engine_detail.setText(text)


class WaveformWidget(QWidget):
    """A cached waveform canvas with a lightweight playhead overlay."""

    seek_requested = Signal(int)

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setMinimumHeight(136)
        self.setSizePolicy(self.sizePolicy().horizontalPolicy(), self.sizePolicy().verticalPolicy())
        self.setAttribute(Qt.WidgetAttribute.WA_OpaquePaintEvent, True)
        self._peaks: list[float] = []
        self._duration_ms = 0
        self._position_ms = 0
        self._cues: list[Cue] = []
        self._selected_row = -1
        self._base: QPixmap | None = None
        self._base_key: tuple[int, int, int] | None = None
        self._revision = 0
        self._time_font = QFont("Cascadia Mono", 8)
        self._empty_font = QFont("Segoe UI", 10)
        self.setCursor(Qt.CursorShape.ArrowCursor)
        self.setToolTip("Click to seek. The waveform is decoded in the background.")

    def set_peaks(self, peaks: list[float], duration_s: float) -> None:
        self._peaks = list(peaks)
        self._duration_ms = max(int(round(duration_s * 1000)), 0)
        self._position_ms = min(self._position_ms, self._duration_ms)
        self._revision += 1
        self._base = None
        self.setCursor(
            Qt.CursorShape.PointingHandCursor if self._peaks else Qt.CursorShape.ArrowCursor
        )
        self.update()

    def clear(self) -> None:
        self._peaks = []
        self._duration_ms = 0
        self._position_ms = 0
        self._cues = []
        self._selected_row = -1
        self._revision += 1
        self._base = None
        self.setCursor(Qt.CursorShape.ArrowCursor)
        self.update()

    def set_cues(self, cues: Iterable[Cue]) -> None:
        self._cues = list(cues)
        self._revision += 1
        self._base = None
        self.update()

    def set_selected(self, row: int) -> None:
        if row == self._selected_row:
            return
        self._selected_row = row
        self.update()

    def set_position(self, ms: int) -> None:
        ms = max(0, min(int(ms), self._duration_ms if self._duration_ms else int(ms)))
        if ms == self._position_ms:
            return
        self._position_ms = ms
        self.update()

    def resizeEvent(self, event) -> None:  # noqa: N802
        self._base = None
        super().resizeEvent(event)

    def _render_base(self) -> QPixmap:
        width = max(self.width(), 1)
        height = max(self.height(), 1)
        key = (width, height, self._revision)
        if self._base is not None and self._base_key == key:
            return self._base
        dpr = max(self.devicePixelRatioF(), 1.0)
        pixmap = QPixmap(int(width * dpr), int(height * dpr))
        pixmap.setDevicePixelRatio(dpr)
        pixmap.fill(Qt.GlobalColor.transparent)
        painter = QPainter(pixmap)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        clip = QPainterPath()
        clip.addRoundedRect(QRectF(0, 0, width, height), 7, 7)
        painter.setClipPath(clip)
        painter.fillRect(QRect(0, 0, width, height), QColor(theme.TOKENS["surface_deep"]))

        grid_pen = QPen(QColor(69, 71, 90, 95), 1)
        painter.setPen(grid_pen)
        for fraction in (0.25, 0.5, 0.75):
            y = int(20 + (height - 42) * fraction)
            painter.drawLine(12, y, width - 12, y)

        if not self._peaks:
            painter.setFont(self._empty_font)
            painter.setPen(QColor(theme.TOKENS["faint"]))
            painter.drawText(
                QRect(16, 0, width - 32, height),
                int(Qt.AlignmentFlag.AlignCenter),
                "No export loaded\nGenerate speech or refresh the latest caption project",
            )
        else:
            left = 12.0
            right = float(width - 12)
            top = 22.0
            bottom = float(height - 24)
            middle = (top + bottom) / 2.0
            amplitude = max((bottom - top) / 2.0, 1.0)
            count = max(2, min(len(self._peaks), int((right - left) // 3) or 2))
            stride = len(self._peaks) / count
            pen = QPen(QColor(137, 180, 250, 155), 2)
            pen.setCapStyle(Qt.PenCapStyle.RoundCap)
            painter.setPen(pen)
            for index in range(count):
                start = int(index * stride)
                end = max(start + 1, int((index + 1) * stride))
                peak = max(self._peaks[start:end], default=0.0)
                h = max(1.0, peak * amplitude)
                x = left + (right - left) * (index + 0.5) / count
                painter.drawLine(QPointF(x, middle - h), QPointF(x, middle + h))

            marker_pen = QPen(QColor(205, 214, 244, 65), 1)
            painter.setPen(marker_pen)
            for cue in self._cues:
                x = left + (right - left) * min(cue.start_ms / max(self._duration_ms, 1), 1.0)
                painter.drawLine(QPointF(x, top), QPointF(x, bottom))

            painter.setFont(self._time_font)
            painter.setPen(QColor(theme.TOKENS["faint"]))
            painter.drawText(12, height - 5, "0:00")
            duration = format_clock(self._duration_ms / 1000.0)
            painter.drawText(QRect(0, height - 19, width - 12, 14), int(Qt.AlignmentFlag.AlignRight), duration)
        painter.end()
        self._base = pixmap
        self._base_key = key
        return pixmap

    def paintEvent(self, _event) -> None:  # noqa: N802
        painter = QPainter(self)
        base = self._render_base()
        painter.drawPixmap(0, 0, base)
        if not self._peaks or self._duration_ms <= 0:
            painter.end()
            return
        width = self.width()
        height = self.height()
        ratio = min(max(self._position_ms / self._duration_ms, 0.0), 1.0)
        play_x = 12.0 + (width - 24.0) * ratio

        if 0 <= self._selected_row < len(self._cues):
            cue = self._cues[self._selected_row]
            x1 = 12.0 + (width - 24.0) * min(cue.start_ms / self._duration_ms, 1.0)
            x2 = 12.0 + (width - 24.0) * min(cue.end_ms / self._duration_ms, 1.0)
            painter.fillRect(QRectF(x1, 20, max(x2 - x1, 1), height - 40), QColor(137, 180, 250, 30))

        painter.fillRect(QRectF(0, 0, play_x, height), QColor(137, 180, 250, 14))
        painter.setPen(QPen(QColor(theme.TOKENS["accent"]), 1.6))
        painter.drawLine(QPointF(play_x, 16), QPointF(play_x, height - 22))
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(theme.TOKENS["accent"]))
        painter.drawEllipse(QPointF(play_x, 16), 3.2, 3.2)
        painter.end()

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if event.button() == Qt.MouseButton.LeftButton and self._peaks and self._duration_ms > 0:
            x = max(0.0, min(event.position().x(), float(self.width())))
            ratio = max(0.0, min((x - 12.0) / max(self.width() - 24.0, 1.0), 1.0))
            self.seek_requested.emit(int(round(ratio * self._duration_ms)))
        super().mousePressEvent(event)


class CaptionInlineEditor(QFrame):
    commit_requested = Signal()

    def __init__(self, start_ms: int, end_ms: int, text: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("InlineEditor")
        layout = QHBoxLayout(self)
        layout.setContentsMargins(8, 7, 8, 7)
        layout.setSpacing(8)
        self.start_edit = QLineEdit(format_timecode(start_ms))
        self.end_edit = QLineEdit(format_timecode(end_ms))
        self.text_edit = QLineEdit(text)
        for field in (self.start_edit, self.end_edit):
            field.setObjectName("InlineTime")
            field.setFixedWidth(112)
            field.setAlignment(Qt.AlignmentFlag.AlignCenter)
            field.setToolTip("Format: HH:MM:SS,mmm")
        self.text_edit.setPlaceholderText("Cue text")
        layout.addWidget(self.start_edit)
        layout.addWidget(self.end_edit)
        layout.addWidget(self.text_edit, 1)
        self.start_edit.returnPressed.connect(self.commit_requested)
        self.end_edit.returnPressed.connect(self.commit_requested)
        self.text_edit.returnPressed.connect(self.commit_requested)
        QTimer.singleShot(0, self._focus_text)

    def _focus_text(self) -> None:
        self.text_edit.setFocus(Qt.FocusReason.MouseFocusReason)
        self.text_edit.selectAll()

    def values(self) -> tuple[int, int, str] | None:
        start = parse_timecode(self.start_edit.text())
        end = parse_timecode(self.end_edit.text())
        text = self.text_edit.text().strip()
        if start is None or end is None or end <= start or not text:
            return None
        return start, end, text


class CaptionDelegate(QStyledItemDelegate):
    ROW_HEIGHT = 82
    _time_font = QFont("Cascadia Mono", 9)
    _body_font = QFont("Segoe UI", 10)
    _small_font = QFont("Segoe UI", 8)

    def sizeHint(self, option: QStyleOptionViewItem, index) -> QSize:  # noqa: N802
        return QSize(option.rect.width(), self.ROW_HEIGHT)

    def paint(self, painter: QPainter, option: QStyleOptionViewItem, index) -> None:
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        selected = bool(option.state & QStyle.StateFlag.State_Selected)
        hovered = bool(option.state & QStyle.StateFlag.State_MouseOver)
        outer = QRectF(option.rect.adjusted(2, 2, -2, -2))
        background = QColor(theme.TOKENS["selected"] if selected else theme.TOKENS["surface_deep"])
        if hovered and not selected:
            background = QColor(theme.TOKENS["surface_alt"])
        painter.setPen(QPen(QColor(theme.TOKENS["accent"] if selected else theme.TOKENS["border"]), 1))
        painter.setBrush(background)
        painter.drawRoundedRect(outer.adjusted(0.5, 0.5, -0.5, -0.5), 7, 7)

        if selected:
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(QColor(theme.TOKENS["accent"]))
            painter.drawRoundedRect(QRectF(outer.left(), outer.top() + 12, 3, outer.height() - 24), 1.5, 1.5)

        start = index.data(int(Qt.ItemDataRole.UserRole) + 2) or 0
        end = index.data(int(Qt.ItemDataRole.UserRole) + 3) or 0
        text = str(index.data(int(Qt.ItemDataRole.UserRole) + 1) or "")
        row = index.row() + 1
        time_box = QRectF(outer.left() + 12, outer.top() + 12, 114, outer.height() - 24)
        painter.setPen(QPen(QColor(theme.TOKENS["border"]), 1))
        painter.setBrush(QColor(theme.TOKENS["surface_alt"]))
        painter.drawRoundedRect(time_box, 5, 5)
        painter.setFont(self._time_font)
        painter.setPen(QColor(theme.TOKENS["accent"]))
        painter.drawText(
            QRectF(time_box.left() + 8, time_box.top() + 4, time_box.width() - 16, 15),
            int(Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter),
            format_timecode(int(start)),
        )
        painter.setPen(QColor(theme.TOKENS["faint"]))
        painter.setFont(self._small_font)
        painter.drawText(
            QRectF(time_box.left() + 8, time_box.bottom() - 17, time_box.width() - 16, 13),
            int(Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter),
            f"{format_timecode(int(end))}  ·  {row:02d}",
        )

        text_left = time_box.right() + 14
        text_width = max(outer.right() - text_left - 12, 10)
        painter.setFont(self._body_font)
        painter.setPen(QColor(theme.TOKENS["text"]))
        metrics = QFontMetrics(self._body_font)
        lines = text.splitlines()[:2] or [""]
        line_height = metrics.height() + 2
        total_height = line_height * len(lines)
        y = outer.center().y() - total_height / 2 + metrics.ascent()
        for line in lines:
            elided = metrics.elidedText(line, Qt.TextElideMode.ElideRight, int(text_width))
            painter.drawText(QPointF(text_left, y), elided)
            y += line_height
        painter.restore()

    def createEditor(self, parent: QWidget, option: QStyleOptionViewItem, index):  # noqa: N802
        start = int(index.data(int(Qt.ItemDataRole.UserRole) + 2) or 0)
        end = int(index.data(int(Qt.ItemDataRole.UserRole) + 3) or 0)
        text = str(index.data(int(Qt.ItemDataRole.UserRole) + 1) or "")
        editor = CaptionInlineEditor(start, end, text, parent)
        editor.commit_requested.connect(lambda: self._commit(editor))
        return editor

    def _commit(self, editor: CaptionInlineEditor) -> None:
        self.commitData.emit(editor)
        self.closeEditor.emit(editor, QStyledItemDelegate.EndEditHint.NoHint)

    def setEditorData(self, editor: CaptionInlineEditor, index) -> None:  # noqa: N802
        start = int(index.data(int(Qt.ItemDataRole.UserRole) + 2) or 0)
        end = int(index.data(int(Qt.ItemDataRole.UserRole) + 3) or 0)
        text = str(index.data(int(Qt.ItemDataRole.UserRole) + 1) or "")
        editor.start_edit.setText(format_timecode(start))
        editor.end_edit.setText(format_timecode(end))
        editor.text_edit.setText(text)
        QTimer.singleShot(0, editor.text_edit.selectAll)

    def setModelData(self, editor: CaptionInlineEditor, model, index) -> None:  # noqa: N802
        values = editor.values()
        if values is None:
            return
        start, end, text = values
        if hasattr(model, "update_cue"):
            model.update_cue(index.row(), start, end, text)
        else:
            model.setData(index, text, int(Qt.ItemDataRole.EditRole))

    def updateEditorGeometry(self, editor: QWidget, option: QStyleOptionViewItem, index) -> None:  # noqa: N802
        editor.setGeometry(option.rect.adjusted(4, 5, -4, -5))


class ProgressPanel(Card):
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__("Live generation", "Measured by the local engine.", parent)
        self.stage_label = text_label("Idle", "CueCount", tone="accent")
        self.stage_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.add_action(self.stage_label)

        top = QHBoxLayout()
        top.setContentsMargins(0, 0, 0, 0)
        top.setSpacing(12)
        self.percent_label = text_label("—", "HeroNumber")
        top.addWidget(self.percent_label, 0, Qt.AlignmentFlag.AlignVCenter)
        meta = QVBoxLayout()
        meta.setContentsMargins(0, 0, 0, 0)
        meta.setSpacing(2)
        self.chunk_label = text_label("Waiting for a script", "ProgressMeta")
        self.phase_label = text_label("Ready when you are", "Muted")
        meta.addWidget(self.chunk_label)
        meta.addWidget(self.phase_label)
        top.addLayout(meta, 1)
        self.body.addLayout(top)

        self.progress = QProgressBar()
        self.progress.setRange(0, 1000)
        self.progress.setValue(0)
        self.progress.setTextVisible(False)
        self.progress.setToolTip("Synthesis progress")
        self.body.addWidget(self.progress)

        metrics = QHBoxLayout()
        metrics.setContentsMargins(0, 0, 0, 0)
        metrics.setSpacing(8)
        self.elapsed_value = self._metric(metrics, "ELAPSED", "—")
        self.eta_value = self._metric(metrics, "REMAINING", "—")
        self.speed_value = self._metric(metrics, "RATE", "—")
        self.body.addLayout(metrics)

    @staticmethod
    def _metric(layout: QHBoxLayout, label: str, value: str) -> QLabel:
        block = QWidget()
        column = QVBoxLayout(block)
        column.setContentsMargins(0, 0, 0, 0)
        column.setSpacing(1)
        column.addWidget(text_label(label, "Kicker"))
        value_label = text_label(value, "MetricValue")
        column.addWidget(value_label)
        layout.addWidget(block, 1)
        return value_label

    def _set_phase(self, text: str, error: bool = False) -> None:
        name = "ErrorText" if error else "Muted"
        if self.phase_label.objectName() != name:
            self.phase_label.setObjectName(name)
            style = self.phase_label.style()
            style.unpolish(self.phase_label)
            style.polish(self.phase_label)
        self.phase_label.setText(text)

    def show_notice(self, message: str) -> None:
        if self.stage_label.text() in ("Working", "Complete"):
            return
        self.stage_label.setText("Needs attention")
        set_tone(self.stage_label, "error")
        self._set_phase(message, error=True)

    def clear_notice(self) -> None:
        if self.stage_label.text() == "Needs attention":
            self.stage_label.setText("Idle")
            set_tone(self.stage_label, "accent")
            self._set_phase("Ready when you are")

    def begin(self, label: str = "Preparing the export") -> None:
        set_tone(self.stage_label, "processing")
        self.stage_label.setText("Working")
        self.percent_label.setText("0%")
        self.chunk_label.setText(label)
        self._set_phase("Chunks are measured one by one")
        self.progress.setValue(0)
        self.elapsed_value.setText("00:00")
        self.eta_value.setText("Estimating…")
        self.speed_value.setText("—")

    def apply_event(self, event: dict[str, Any]) -> None:
        percent = float(event.get("percent", 0.0) or 0.0) * 100.0
        self.percent_label.setText(f"{percent:.0f}%")
        self.progress.setValue(int(max(0.0, min(percent * 10.0, 1000.0))))
        total = int(event.get("total", 0) or 0)
        done = int(event.get("done", 0) or 0)
        self.chunk_label.setText(
            f"{done} / {total} chunks" if total else "Preparing the export"
        )
        stage = str(event.get("stage", "Synthesising speech"))
        self._set_phase(stage)
        self.stage_label.setText("Complete" if total and done >= total else "Working")
        set_tone(self.stage_label, "ready" if total and done >= total else "processing")
        elapsed = float(event.get("elapsed_s", 0.0) or 0.0)
        self.elapsed_value.setText(format_clock(elapsed))
        remaining = event.get("remaining_s")
        if remaining is None and total and done >= total:
            self.eta_value.setText("Finishing")
        elif remaining is None:
            self.eta_value.setText("Estimating…")
        else:
            self.eta_value.setText(format_clock(float(remaining)))
        cps = event.get("chars_per_second")
        rtf = event.get("realtime_factor")
        parts = []
        if cps is not None:
            parts.append(f"{float(cps):.0f} c/s")
        if rtf is not None:
            parts.append(f"{float(rtf):.2f}×")
        self.speed_value.setText(" · ".join(parts) if parts else "—")

    def finish(self, note: str = "Export complete") -> None:
        self.progress.setValue(1000)
        self.percent_label.setText("100%")
        self.stage_label.setText("Complete")
        set_tone(self.stage_label, "ready")
        self._set_phase(note)
        self.eta_value.setText("Done")
        self.chunk_label.setText("All chunks completed")

    def fail(self, message: str) -> None:
        self.stage_label.setText("Error")
        set_tone(self.stage_label, "error")
        self._set_phase(message, error=True)
        self.eta_value.setText("—")

    def reset(self) -> None:
        self.stage_label.setText("Idle")
        set_tone(self.stage_label, "accent")
        self.percent_label.setText("—")
        self.chunk_label.setText("Waiting for a script")
        self._set_phase("Ready when you are")
        self.progress.setValue(0)
        self.elapsed_value.setText("—")
        self.eta_value.setText("—")
        self.speed_value.setText("—")


class MetricPlot(QWidget):
    """A dependency-free sparkline; no chart library or extra process."""

    def __init__(
        self,
        title: str,
        unit: str,
        color: str = "accent",
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.title = title
        self.unit = unit
        self.color = QColor(theme.TOKENS[color])
        self._values: list[float] = []
        self.setMinimumHeight(116)
        self.setSizePolicy(self.sizePolicy().horizontalPolicy(), self.sizePolicy().verticalPolicy())
        self._font_small = QFont("Segoe UI", 8)
        self._font_value = QFont("Cascadia Mono", 9)
        self._font_empty = QFont("Segoe UI", 9)

    def set_values(self, values: Iterable[float]) -> None:
        self._values = [float(value) for value in values]
        self.update()

    def append(self, value: float) -> None:
        self._values.append(float(value))
        if len(self._values) > 300:
            del self._values[: len(self._values) - 300]
        self.update()

    def clear(self) -> None:
        self._values.clear()
        self.update()

    def paintEvent(self, _event) -> None:  # noqa: N802
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        width = self.width()
        height = self.height()
        painter.setFont(self._font_small)
        painter.setPen(QColor(theme.TOKENS["faint"]))
        painter.drawText(0, 10, self.title.upper())
        if self._values:
            painter.setFont(self._font_value)
            painter.setPen(self.color)
            painter.drawText(
                QRect(0, 0, width, 14),
                int(Qt.AlignmentFlag.AlignRight),
                f"{self._values[-1]:.1f}{self.unit}",
            )
        painter.setPen(QPen(QColor(69, 71, 90, 90), 1))
        top = 26.0
        bottom = float(height - 8)
        for fraction in (0.0, 0.5, 1.0):
            y = top + (bottom - top) * fraction
            painter.drawLine(QPointF(0, y), QPointF(width, y))
        if len(self._values) < 2:
            painter.setFont(self._font_empty)
            painter.setPen(QColor(theme.TOKENS["faint"]))
            painter.drawText(
                QRect(0, 24, width, height - 24),
                int(Qt.AlignmentFlag.AlignCenter),
                "Waiting for measured chunks",
            )
            painter.end()
            return
        low = min(self._values)
        high = max(self._values)
        if high - low < 1e-9:
            high = low + 1.0
        steps = len(self._values) - 1
        path = QPainterPath()
        for index, value in enumerate(self._values):
            x = width * index / steps
            y = bottom - (value - low) / (high - low) * (bottom - top - 4)
            if index == 0:
                path.moveTo(x, y)
            else:
                path.lineTo(x, y)
        fill = QPainterPath(path)
        fill.lineTo(width, bottom)
        fill.lineTo(0, bottom)
        fill.closeSubpath()
        gradient = QLinearGradient(0, top, 0, bottom)
        fill_color = QColor(self.color)
        fill_color.setAlpha(48)
        gradient.setColorAt(0, fill_color)
        transparent = QColor(self.color)
        transparent.setAlpha(0)
        gradient.setColorAt(1, transparent)
        painter.fillPath(fill, gradient)
        painter.setPen(QPen(self.color, 1.7))
        painter.drawPath(path)
        painter.end()
