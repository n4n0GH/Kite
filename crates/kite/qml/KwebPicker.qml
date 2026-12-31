import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The picker of a date or time input in a page that kweb shows (KwebView.pickRequested): a
// calendar for a date, a date and time, a week or a month, and the hours and minutes for
// a time, in the desktop's style, under the input. Values come and go as the HTML standard
// writes them ("2026-12-09", "14:30", "2026-12-09T14:30", "2026-12", "2026-W50").
// `picked(value)` says what was chosen (an empty value clears the input), `dismissed()`
// that the picker was closed without.
QQC2.Popup {
    id: pop
    required property var request
    signal picked(string value)
    signal dismissed()

    readonly property string kind: request.kind
    readonly property bool hasDate: kind === "date" || kind === "datetime-local" || kind === "week"
    readonly property bool hasTime: kind === "time" || kind === "datetime-local"
    // Seconds where the input counts them.
    readonly property bool hasSeconds: hasTime && (request.step === 0 || request.step % 60 !== 0 || /:\d\d:\d\d/.test(request.value))

    // What is shown, a year and a month (0 to 11) for the calendar, and what is chosen: a day
    // (0: none), a week, and the time.
    property int year: new Date().getFullYear()
    property int month: new Date().getMonth()
    // (The day with a month and a year of its own: others may be looked at.)
    property int day: 0
    property int dayMonth: month
    property int dayYear: year
    property int week: 0
    property int weekYear: 0
    property bool answered: false

    function pad(n, width) { return String(n).padStart(width || 2, "0") }
    // The ISO week of a date: [year, week].
    function isoWeek(y, m, d) {
        const date = new Date(Date.UTC(y, m, d))
        const weekday = (date.getUTCDay() + 6) % 7
        date.setUTCDate(date.getUTCDate() - weekday + 3)
        const first = new Date(Date.UTC(date.getUTCFullYear(), 0, 4))
        return [date.getUTCFullYear(), 1 + Math.round(((date - first) / 86400000 - 3 + ((first.getUTCDay() + 6) % 7)) / 7)]
    }
    // The Monday of an ISO week: [year, month, day].
    function mondayOf(y, w) {
        const fourth = new Date(Date.UTC(y, 0, 4))
        const monday = new Date(fourth)
        monday.setUTCDate(fourth.getUTCDate() - ((fourth.getUTCDay() + 6) % 7) + (w - 1) * 7)
        return [monday.getUTCFullYear(), monday.getUTCMonth(), monday.getUTCDate()]
    }
    function dateText(y, m, d) { return pad(y, 4) + "-" + pad(m + 1) + "-" + pad(d) }
    function timeText() {
        return pad(hours.value) + ":" + pad(minutes.value) + (hasSeconds ? ":" + pad(seconds.value) : "")
    }
    // Whether a day may be chosen: within the input's min and max.
    function allowed(y, m, d) {
        const text = kind === "week" ? (() => { const w = isoWeek(y, m, d); return pad(w[0], 4) + "-W" + pad(w[1]) })() : dateText(y, m, d)
        const min = (request.min || "").split("T")[0], max = (request.max || "").split("T")[0]
        return (!min || text >= min) && (!max || text <= max)
    }
    function answer(value) {
        if (answered) return
        answered = true
        picked(value)
        close()
    }
    function chooseDay(y, m, d) {
        if (!allowed(y, m, d)) return
        if (kind === "date") answer(dateText(y, m, d))
        else if (kind === "week") { const w = isoWeek(y, m, d); answer(pad(w[0], 4) + "-W" + pad(w[1])) }
        else { year = dayYear = y; month = dayMonth = m; day = d }
    }
    Component.onCompleted: {
        const v = request.value || ""
        let m
        if ((m = /^(\d{4,})-(\d\d)-(\d\d)/.exec(v))) { year = +m[1]; month = +m[2] - 1; day = +m[3] }
        else if ((m = /^(\d{4,})-W(\d\d)$/.exec(v))) { weekYear = +m[1]; week = +m[2]; const at = mondayOf(weekYear, week); year = at[0]; month = at[1] }
        else if ((m = /^(\d{4,})-(\d\d)$/.exec(v))) { year = +m[1]; month = +m[2] - 1; day = 1 }
        const now = new Date()
        if (kind === "datetime-local" && day === 0) day = now.getDate()
        dayYear = year; dayMonth = month
        if (kind === "datetime-local" && !allowed(year, month, day)) day = 0
        if ((m = /(\d\d):(\d\d)(?::(\d\d))?/.exec(v))) { hours.value = +m[1]; minutes.value = +m[2]; seconds.value = +(m[3] || 0) }
        else { hours.value = now.getHours(); minutes.value = now.getMinutes() }
    }
    onClosed: {
        if (!answered) { answered = true; dismissed() }
        destroy()
    }

    x: Math.max(0, Math.min(request.x, (parent ? parent.width : 0) - width))
    // Under the input; above it where there is no room below; and where there is room
    // for neither, as low as shows all of it (over the input, then).
    y: {
        const room = parent ? parent.height : 0
        if (request.y + request.height + height <= room) return request.y + request.height
        if (request.y - height >= 0) return request.y - height
        return Math.max(0, room - height)
    }
    padding: Kirigami.Units.largeSpacing
    modal: false
    focus: true
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

    contentItem: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        // The month shown, and the year: a step back and on, and the year to type.
        RowLayout {
            visible: pop.kind !== "time"
            Layout.fillWidth: true
            KiteToolButton {
                visible: pop.kind !== "month"
                icon.name: "go-previous"
                onClicked: { if (pop.month === 0) { pop.month = 11; pop.year-- } else pop.month-- }
                QQC2.ToolTip.text: "Previous month"; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.Label {
                visible: pop.kind !== "month"
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                font.bold: true
                text: Qt.locale().standaloneMonthName(pop.month, Locale.LongFormat)
            }
            Item { visible: pop.kind === "month"; Layout.fillWidth: true }
            QQC2.SpinBox {
                Accessible.name: "Year"
                from: 1; to: 9999
                editable: true
                value: pop.year
                textFromValue: v => String(v)
                onValueModified: pop.year = value
            }
            KiteToolButton {
                visible: pop.kind !== "month"
                icon.name: "go-next"
                onClicked: { if (pop.month === 11) { pop.month = 0; pop.year++ } else pop.month++ }
                QQC2.ToolTip.text: "Next month"; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }

        // The days of the month, with the weeks' numbers for a week input.
        GridLayout {
            visible: pop.hasDate
            columns: 2
            rowSpacing: 0; columnSpacing: Kirigami.Units.smallSpacing
            Item { visible: pop.kind === "week"; implicitWidth: 1; implicitHeight: 1 }
            QQC2.DayOfWeekRow {
                Layout.fillWidth: true
                Layout.columnSpan: pop.kind === "week" ? 1 : 2
                locale: grid.locale
                delegate: QQC2.Label {
                    required property var model
                    horizontalAlignment: Text.AlignHCenter
                    text: model.shortName
                    color: Kirigami.Theme.disabledTextColor
                    font: Kirigami.Theme.smallFont
                }
            }
            QQC2.WeekNumberColumn {
                visible: pop.kind === "week"
                Layout.fillHeight: true
                month: grid.month; year: grid.year; locale: grid.locale
                delegate: QQC2.Label {
                    required property var model
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    text: model.weekNumber
                    color: Kirigami.Theme.disabledTextColor
                    font: Kirigami.Theme.smallFont
                }
            }
            QQC2.MonthGrid {
                id: grid
                Layout.fillWidth: true
                Layout.columnSpan: pop.kind === "week" ? 1 : 2
                month: pop.month
                year: pop.year
                // (ISO weeks begin on a Monday, whatever the place.)
                locale: pop.kind === "week" ? Qt.locale("en_GB") : Qt.locale()
                delegate: QQC2.ItemDelegate {
                    id: cell
                    required property var model
                    readonly property bool inWeek: pop.kind === "week" && pop.week > 0
                        && pop.isoWeek(model.year, model.month, model.day)[0] === pop.weekYear && pop.isoWeek(model.year, model.month, model.day)[1] === pop.week
                    readonly property bool chosen: inWeek || (pop.kind !== "week" && pop.day === model.day && pop.dayMonth === model.month && pop.dayYear === model.year)
                    implicitWidth: Kirigami.Units.gridUnit * 2
                    implicitHeight: Kirigami.Units.gridUnit * 1.6
                    enabled: pop.allowed(model.year, model.month, model.day)
                    highlighted: chosen
                    opacity: model.month === grid.month ? 1 : 0.45
                    contentItem: QQC2.Label {
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        text: cell.model.day
                        font.bold: cell.model.today
                        color: cell.chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }
                    onClicked: pop.chooseDay(model.year, model.month, model.day)
                }
            }
        }

        // The twelve months, for a month input.
        GridLayout {
            visible: pop.kind === "month"
            columns: 3
            Repeater {
                model: 12
                QQC2.Button {
                    required property int index
                    Layout.fillWidth: true
                    text: Qt.locale().standaloneMonthName(index, Locale.ShortFormat)
                    highlighted: pop.day > 0 && pop.dayMonth === index && pop.dayYear === pop.year
                    enabled: {
                        const text = pop.pad(pop.year, 4) + "-" + pop.pad(index + 1)
                        return (!pop.request.min || text >= pop.request.min) && (!pop.request.max || text <= pop.request.max)
                    }
                    onClicked: pop.answer(pop.pad(pop.year, 4) + "-" + pop.pad(index + 1))
                }
            }
        }

        // The time: hours and minutes, and seconds where the input counts them.
        RowLayout {
            visible: pop.hasTime
            Layout.alignment: Qt.AlignHCenter
            QQC2.SpinBox { id: hours; Accessible.name: "Hours"; from: 0; to: 23; editable: true; wrap: true; textFromValue: v => pop.pad(v) }
            QQC2.Label { text: ":" }
            QQC2.SpinBox { id: minutes; Accessible.name: "Minutes"; from: 0; to: 59; editable: true; wrap: true; textFromValue: v => pop.pad(v) }
            QQC2.Label { text: ":"; visible: pop.hasSeconds }
            QQC2.SpinBox { id: seconds; Accessible.name: "Seconds"; visible: pop.hasSeconds; from: 0; to: 59; editable: true; wrap: true; textFromValue: v => pop.pad(v) }
        }

        RowLayout {
            Layout.fillWidth: true
            QQC2.Button {
                text: "Clear"
                icon.name: "edit-clear"
                onClicked: pop.answer("")
            }
            Item { Layout.fillWidth: true }
            QQC2.Button {
                text: pop.kind === "time" ? "Now" : "Today"
                onClicked: {
                    const now = new Date()
                    if (pop.kind === "time") { hours.value = now.getHours(); minutes.value = now.getMinutes(); seconds.value = 0; return }
                    if (pop.kind === "month") { pop.answer(pop.pad(now.getFullYear(), 4) + "-" + pop.pad(now.getMonth() + 1)); return }
                    pop.year = now.getFullYear(); pop.month = now.getMonth()
                    pop.chooseDay(now.getFullYear(), now.getMonth(), now.getDate())
                }
            }
            QQC2.Button {
                visible: pop.hasTime
                text: "OK"
                icon.name: "dialog-ok"
                highlighted: true
                enabled: pop.kind === "time" || pop.day > 0
                onClicked: pop.answer(pop.kind === "time" ? pop.timeText() : pop.dateText(pop.dayYear, pop.dayMonth, pop.day) + "T" + pop.timeText())
            }
        }
    }
}
