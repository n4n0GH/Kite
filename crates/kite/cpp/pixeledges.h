// Edges in a picture of a page, for the measuring tool of kweb's developer tools
// (qml/KwebDevMeasure.qml), as PixelSnap measures on a Mac: from a point, how far the
// colour there goes in each direction before it changes; and the box that what is
// drawn inside a rectangle takes up (the rectangle's background left out).
//
// The picture is one the tools grab of the page's view (Item.grabToImage); the
// places given and answered are the view's (logical pixels), whatever the screen's
// scale makes of them in the picture.
#pragma once

#include <QImage>
#include <QObject>
#include <QRectF>
#include <QVariant>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class PixelEdges : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(bool ready READ ready NOTIFY changed)

public:
    using QObject::QObject;

    bool ready() const { return !m_image.isNull(); }

    // The picture (a grab result's `image`), of a view this wide and high.
    Q_INVOKABLE void take(const QVariant &image, qreal width, qreal height);
    Q_INVOKABLE void clear();

    // From (x, y): where the colour there ends to the left, right, above and below,
    // as {left, right, top, bottom}: the places of the edges in the view (the
    // picture's own edges where the colour goes on to them). A colour counts as
    // another when one of its channels differs by more than `tolerance`.
    Q_INVOKABLE QVariantMap rays(qreal x, qreal y, int tolerance) const;

    // The box of what is drawn inside `area` (a rectangle of the view): the pixels
    // that differ from the colour of its corners. `area` itself where nothing does.
    Q_INVOKABLE QRectF snap(const QRectF &area, int tolerance) const;

Q_SIGNALS:
    void changed();

private:
    QImage m_image;
    qreal m_scaleX = 1;
    qreal m_scaleY = 1;
};
