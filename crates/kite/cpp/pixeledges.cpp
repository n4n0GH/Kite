#include "pixeledges.h"

#include <QtGlobal>
#include <algorithm>
#include <cstdlib>

namespace {

bool differs(QRgb a, QRgb b, int tolerance)
{
    return std::abs(qRed(a) - qRed(b)) > tolerance
        || std::abs(qGreen(a) - qGreen(b)) > tolerance
        || std::abs(qBlue(a) - qBlue(b)) > tolerance;
}

}

void PixelEdges::take(const QVariant &image, qreal width, qreal height)
{
    QImage picture = image.value<QImage>();
    if (picture.isNull() || width <= 0 || height <= 0) {
        clear();
        return;
    }
    m_image = picture.convertToFormat(QImage::Format_RGB32);
    m_scaleX = m_image.width() / width;
    m_scaleY = m_image.height() / height;
    Q_EMIT changed();
}

void PixelEdges::clear()
{
    if (m_image.isNull())
        return;
    m_image = QImage();
    Q_EMIT changed();
}

QVariantMap PixelEdges::rays(qreal x, qreal y, int tolerance) const
{
    QVariantMap out;
    if (m_image.isNull())
        return out;
    const int w = m_image.width(), h = m_image.height();
    const int px = std::clamp(int(x * m_scaleX), 0, w - 1);
    const int py = std::clamp(int(y * m_scaleY), 0, h - 1);
    const QRgb *row = reinterpret_cast<const QRgb *>(m_image.constScanLine(py));
    const QRgb base = row[px];

    int left = px;
    while (left > 0 && !differs(row[left - 1], base, tolerance))
        left--;
    int right = px + 1;
    while (right < w && !differs(row[right], base, tolerance))
        right++;
    auto at = [this](int cx, int cy) {
        return reinterpret_cast<const QRgb *>(m_image.constScanLine(cy))[cx];
    };
    int top = py;
    while (top > 0 && !differs(at(px, top - 1), base, tolerance))
        top--;
    int bottom = py + 1;
    while (bottom < h && !differs(at(px, bottom), base, tolerance))
        bottom++;

    out.insert(QStringLiteral("left"), left / m_scaleX);
    out.insert(QStringLiteral("right"), right / m_scaleX);
    out.insert(QStringLiteral("top"), top / m_scaleY);
    out.insert(QStringLiteral("bottom"), bottom / m_scaleY);
    return out;
}

QRectF PixelEdges::snap(const QRectF &area, int tolerance) const
{
    if (m_image.isNull())
        return area;
    const int w = m_image.width(), h = m_image.height();
    const int x0 = std::clamp(int(area.left() * m_scaleX), 0, w - 1);
    const int y0 = std::clamp(int(area.top() * m_scaleY), 0, h - 1);
    const int x1 = std::clamp(int(area.right() * m_scaleX), x0 + 1, w);
    const int y1 = std::clamp(int(area.bottom() * m_scaleY), y0 + 1, h);
    auto at = [this](int cx, int cy) {
        return reinterpret_cast<const QRgb *>(m_image.constScanLine(cy))[cx];
    };
    // The background: the colour most of the corners have (the top left's if none).
    const QRgb corners[4] = {at(x0, y0), at(x1 - 1, y0), at(x0, y1 - 1), at(x1 - 1, y1 - 1)};
    QRgb background = corners[0];
    int most = 0;
    for (const QRgb c : corners) {
        int n = 0;
        for (const QRgb d : corners)
            n += differs(c, d, tolerance) ? 0 : 1;
        if (n > most) {
            most = n;
            background = c;
        }
    }

    int minX = x1, minY = y1, maxX = -1, maxY = -1;
    for (int cy = y0; cy < y1; cy++) {
        const QRgb *row = reinterpret_cast<const QRgb *>(m_image.constScanLine(cy));
        for (int cx = x0; cx < x1; cx++) {
            if (!differs(row[cx], background, tolerance))
                continue;
            minX = std::min(minX, cx);
            maxX = std::max(maxX, cx);
            minY = std::min(minY, cy);
            maxY = std::max(maxY, cy);
        }
    }
    if (maxX < 0)
        return area;
    return QRectF(minX / m_scaleX, minY / m_scaleY, (maxX + 1 - minX) / m_scaleX, (maxY + 1 - minY) / m_scaleY);
}
