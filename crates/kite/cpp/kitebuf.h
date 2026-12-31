// Bytes that Rust hands to C++ (`KiteBuf` in src/ffi.rs, with the same layout), which are
// freed by Rust again.
#pragma once

#include <QByteArray>

#include <cstddef>

extern "C" {
struct KiteBuf { unsigned char *ptr; size_t len; size_t cap; };
void kite_buf_free(KiteBuf b);
}

inline QByteArray takeBuf(KiteBuf b)
{
    QByteArray out(reinterpret_cast<const char *>(b.ptr), qsizetype(b.len));
    kite_buf_free(b);
    return out;
}
