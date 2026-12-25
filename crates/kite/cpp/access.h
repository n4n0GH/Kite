// kweb's pages on the desktop's accessibility bus (AT-SPI), for screen readers: access.cpp.
#pragma once

#include <QtGlobal>

class KwebView;

namespace KiteAccess {
// Watches for assistive technology. Until there is some nothing else here does anything.
void start();
// A view is there under this number of the engine's, or is no longer.
void add(KwebView *view, quint64 number);
void remove(KwebView *view);
// The view got the keyboard, or lost it.
void setActive(KwebView *view, bool active);
}
