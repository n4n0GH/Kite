// Printing: Qt's print dialog, then the page as a PDF made by its engine (either of
// them) for the chosen paper (Main.qml), which goes to CUPS with lp or lpr. QtWebEngine's
// QML view has no way to print to a printer itself; this keeps the text sharp too.
#include <QComboBox>
#include <QDoubleSpinBox>
#include <QFile>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPageRanges>
#include <QPageSize>
#include <QPrintDialog>
#include <QSet>
#include <QStandardPaths>
#include <QPrinter>
#include <QSaveFile>
#include <QProcess>
#include <QPointer>
#include <QTemporaryDir>
#include <QTimer>
#include <QWindow>
#include <QtPrintSupport/qprintengine.h>
#include <langinfo.h>
#include <utility>

extern "C" void kite_print_chosen(const char *json);
extern "C" void kite_print_done(int ok, const char *message);

// A print job: from the dialog, which it belongs to, until its PDF is sent off or saved.
// (Each has its own: another can be asked for while lp still sends the one before.)
struct PrintJob : QObject {
    QPrinter printer{QPrinter::HighResolution};
    QTemporaryDir dir;   // (Only the user can read it. Goes with the PDF.)
    QString title;
    // The user accepted the dialog's panel of paper and margins.
    bool panelAccepted = false;
    QString pdf() const { return dir.filePath(QStringLiteral("page.pdf")); }
};
// The one whose PDF is being made (Main.qml holds back another until it is).
static PrintJob *g_making = nullptr;

// What Kite offers instead of the driver's defaults: the paper of the user's
// locale (LC_PAPER; generic drivers say Letter wherever they are), and half-inch
// margins (printers have their own limits, and it reads better).
static QPageSize localePaper(const QPageSize &otherwise)
{
    const auto width = int(reinterpret_cast<intptr_t>(nl_langinfo(_NL_PAPER_WIDTH)));
    const auto height = int(reinterpret_cast<intptr_t>(nl_langinfo(_NL_PAPER_HEIGHT)));
    if (width == 210 && height == 297) return QPageSize(QPageSize::A4);
    if (width == 216 && height == 279) return QPageSize(QPageSize::Letter);
    return otherwise;
}
static const double kMarginMm = 12.7;

// The dialog overrides what is set on the printer with the driver's defaults,
// both as it opens and when accepted, and its paper and margins are in a panel
// made when first opened. So: this fills that panel in when it appears (found
// by Qt's names for its fields; with other names it just shows the driver's),
// and notes when it is accepted, which is when its values are the user's.
static void watchPropertiesPanel(QPrintDialog *dialog, PrintJob *job)
{
    auto *timer = new QTimer(dialog);
    timer->setInterval(50);
    QObject::connect(timer, &QTimer::timeout, dialog, [dialog, job, last = QPointer<QComboBox>(), seen = QSet<QDialog *>()]() mutable {
        for (QDialog *panel : dialog->findChildren<QDialog *>()) {
            if (seen.contains(panel)) continue;
            seen.insert(panel);
            QObject::connect(panel, &QDialog::accepted, dialog, [job] { job->panelAccepted = true; });
        }
        auto *sizes = dialog->findChild<QComboBox *>(QStringLiteral("pageSizeCombo"));
        if (!sizes || sizes == last) return;
        last = sizes;
        const int at = sizes->findData(QVariant::fromValue(localePaper(QPageSize())));
        if (at >= 0) sizes->setCurrentIndex(at);
        const auto *units = dialog->findChild<QComboBox *>(QStringLiteral("unitCombo"));
        const QPageLayout::Unit unit = units ? units->currentData().value<QPageLayout::Unit>() : QPageLayout::Millimeter;
        const double value = unit == QPageLayout::Millimeter ? kMarginMm : unit == QPageLayout::Inch ? 0.5 : unit == QPageLayout::Point ? 36 : kMarginMm;
        for (const char *name : {"topMargin", "bottomMargin", "leftMargin", "rightMargin"})
            if (auto *margin = dialog->findChild<QDoubleSpinBox *>(QString::fromLatin1(name))) margin->setValue(value);
    });
    timer->start();
}

extern "C" void kite_cpp_print_dialog(const char *title)
{
    auto *job = new PrintJob;
    job->title = QString::fromUtf8(title);
    job->printer.setDocName(job->title);
    auto *dialog = new QPrintDialog(&job->printer);
    job->setParent(dialog);
    dialog->setWindowTitle(QStringLiteral("Print — %1").arg(job->title));
    dialog->setOption(QAbstractPrintDialog::PrintToFile, true);
    dialog->setOption(QAbstractPrintDialog::PrintPageRange, true);
    dialog->setOption(QAbstractPrintDialog::PrintCollateCopies, true);
    dialog->setAttribute(Qt::WA_DeleteOnClose);
    QWindow *from = QGuiApplication::focusWindow();
    QObject::connect(dialog, &QDialog::finished, dialog, [job](int result) {
        if (result != QDialog::Accepted) {
            kite_print_chosen("");
            return;
        }
        job->setParent(nullptr);
        delete std::exchange(g_making, job);
        QPrinter &printer = job->printer;
        // Nothing was chosen (the panel unopened, or cancelled): Kite's defaults
        // apply, as the panel would have shown.
        if (!job->panelAccepted) {
            printer.setPageSize(localePaper(printer.pageLayout().pageSize()));
            printer.setPageMargins(QMarginsF(kMarginMm, kMarginMm, kMarginMm, kMarginMm), QPageLayout::Millimeter);
        }
        const QPageLayout layout = printer.pageLayout();
        const QPageSize::PageSizeId size = layout.pageSize().id();
        const QMarginsF margins = layout.margins(QPageLayout::Millimeter);
        // (Of a file only the pages asked for are written; a printer is told them, below.)
        QJsonArray pages;
        if (!printer.outputFileName().isEmpty())
            for (const QPageRanges::Range &range : printer.pageRanges().toRangeList()) pages.append(QJsonArray{range.from, range.to});
        QJsonObject o{{QStringLiteral("path"), job->pdf()},
                      {QStringLiteral("pages"), pages},
                      {QStringLiteral("margins"), QJsonArray{margins.top(), margins.right(), margins.bottom(), margins.left()}},
                      {QStringLiteral("pageSize"), int(size == QPageSize::Custom ? QPageSize::A4 : size)},
                      {QStringLiteral("landscape"), layout.orientation() == QPageLayout::Landscape},
                      // (kweb takes the sheet as it is held, in millimetres; and a page may
                      // have margins of its own where the user has chosen none.)
                      {QStringLiteral("width"), layout.fullRect(QPageLayout::Millimeter).width()},
                      {QStringLiteral("height"), layout.fullRect(QPageLayout::Millimeter).height()},
                      {QStringLiteral("marginsChosen"), job->panelAccepted}};
        kite_print_chosen(QJsonDocument(o).toJson(QJsonDocument::Compact).constData());
    });
    dialog->winId();
    if (from && dialog->windowHandle()) dialog->windowHandle()->setTransientParent(from);
    dialog->open();
    watchPropertiesPanel(dialog, job);
}

// The options lp gets for the dialog's choices; or lpr, which is the one CUPS
// command Flatpak's runtime has, and names three of them differently.
static QStringList lpArguments(const PrintJob &job, bool lpr)
{
    const QPrinter &printer = job.printer;
    QStringList args{lpr ? QStringLiteral("-P") : QStringLiteral("-d"), printer.printerName(),
                     lpr ? QStringLiteral("-T") : QStringLiteral("-t"), job.title};
    if (printer.copyCount() > 1) {
        args << (lpr ? QStringLiteral("-#") : QStringLiteral("-n")) << QString::number(printer.copyCount());
        if (printer.collateCopies()) args << QStringLiteral("-o") << QStringLiteral("collate=true");
    }
    QStringList options;
    switch (printer.duplex()) {
    case QPrinter::DuplexNone: options << QStringLiteral("sides=one-sided"); break;
    case QPrinter::DuplexLongSide: options << QStringLiteral("sides=two-sided-long-edge"); break;
    case QPrinter::DuplexShortSide: options << QStringLiteral("sides=two-sided-short-edge"); break;
    default: break;
    }
    if (printer.colorMode() == QPrinter::GrayScale) options << QStringLiteral("print-color-mode=monochrome");
    const QString media = printer.pageLayout().pageSize().key();
    if (!media.isEmpty()) options << QStringLiteral("media=%1").arg(media);
    // The rest of the dialog's printer properties (pairs of name and value,
    // Qt's QCUPSSupport keeps them under this key). The PDF is already turned
    // for landscape.
    const QPrintEngine::PrintEnginePropertyKey cupsOptions = QPrintEngine::PrintEnginePropertyKey(0xfe00);
    const QStringList pairs = printer.printEngine()->property(cupsOptions).toStringList();
    for (qsizetype i = 0; i + 1 < pairs.size(); i += 2) {
        if (pairs[i] == QStringLiteral("landscape")) continue;
        const QString name = pairs[i] + QLatin1Char('=');
        options.erase(std::remove_if(options.begin(), options.end(), [&](const QString &o) { return o.startsWith(name); }), options.end());
        options << name + pairs[i + 1];
    }
    if (!printer.pageRanges().isEmpty()) options << QStringLiteral("page-ranges=%1").arg(printer.pageRanges().toString());
    for (const QString &o : options) args << QStringLiteral("-o") << o;
    args << job.pdf();
    return args;
}

// The PDF is there: to the file or printer chosen.
extern "C" void kite_cpp_print_submit()
{
    PrintJob *job = std::exchange(g_making, nullptr);
    if (!job) return;
    const QString file = job->printer.outputFileName();
    if (!file.isEmpty()) {
        // (One that was there stays until the new one is whole.)
        QFile pdf(job->pdf());
        QSaveFile out(file);
        out.setDirectWriteFallback(true);
        const bool ok = pdf.open(QIODevice::ReadOnly) && out.open(QIODevice::WriteOnly) && out.write(pdf.readAll()) == pdf.size() && out.commit();
        const QByteArray message = (ok ? QStringLiteral("Saved %1") : QStringLiteral("Could not write %1")).arg(file).toUtf8();
        delete job;
        kite_print_done(ok, message.constData());
        return;
    }
    const bool lpr = QStandardPaths::findExecutable(QStringLiteral("lp")).isEmpty();
    auto *lp = new QProcess;
    job->setParent(lp);
    const QString printerName = job->printer.printerName();
    QObject::connect(lp, &QProcess::errorOccurred, lp, [lp](QProcess::ProcessError e) {
        if (e != QProcess::FailedToStart) return;
        kite_print_done(0, "Printing needs CUPS' lp or lpr command; neither was found");
        lp->deleteLater();
    });
    QObject::connect(lp, &QProcess::finished, lp, [lp, printerName](int code, QProcess::ExitStatus) {
        const QByteArray message = code == 0 ? QStringLiteral("Sent to %1").arg(printerName).toUtf8()
                                             : QStringLiteral("Printing failed: %1").arg(QString::fromLocal8Bit(lp->readAllStandardError()).trimmed()).toUtf8();
        kite_print_done(code == 0, message.constData());
        lp->deleteLater();
    });
    lp->start(lpr ? QStringLiteral("lpr") : QStringLiteral("lp"), lpArguments(*job, lpr));
}

extern "C" void kite_cpp_print_cancel()
{
    delete std::exchange(g_making, nullptr);
}
