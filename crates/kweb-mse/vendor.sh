#!/bin/sh
# Makes gst-mse/: GStreamer's Media Source library (gst-plugins-bad, gst-libs/gst/mse)
# as kweb builds it into itself, and GStreamer's AV1 parser (gst/videoparsers/gstav1parse.c)
# under kweb's name, `kwebav1parse` (README.md says why).
#
#   1. the library's files, as they are at the commit below;
#   2. every name of the library's own changed from Gst… to Kweb… (types, functions,
#      macros, the include folder), so that this copy and a system's own copy of the
#      library can be in one process without their types colliding;
#   3. the files meson would generate (the enum types);
#   4. kweb's changes: changes.patch (README.md says what they are and why).
#
# Run it after changing the commit, and to check that gst-mse/ is what it says it is.
# To change the library: edit gst-mse/, then `vendor.sh --patch` writes changes.patch
# anew from the difference.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
commit=ed155c052020f80c6266be53a04c6f2ffe9d6607   # branch 1.28, 2026-06-09
base="https://raw.githubusercontent.com/GStreamer/gstreamer/$commit/subprojects/gst-plugins-bad/gst-libs/gst/mse"
public="gstmediasource.h gstsourcebuffer.h gstsourcebufferlist.h gstmsesrc.h mse.h mse-prelude.h"
private="gstappendpipeline-private.h gstmediasourcesamplemap-private.h gstmediasourcetrackbuffer-private.h gstmediasourcetrack-private.h gstmseeventqueue-private.h gstmselogging-private.h gstmsemediatype-private.h"
other="gstmediasource-private.h gstmsesrc-private.h gstsourcebuffer-private.h gstsourcebufferlist-private.h"
sources="gstappendpipeline.c gstmediasource.c gstmediasourcesamplemap.c gstmediasourcetrack.c gstmediasourcetrackbuffer.c gstmseeventqueue.c gstmselogging.c gstmsemediatype.c gstmsesrc.c gstsourcebuffer.c gstsourcebufferlist.c"
parser_base="https://raw.githubusercontent.com/GStreamer/gstreamer/$commit/subprojects/gst-plugins-bad/gst/videoparsers"
parser="gstav1parse.c gstav1parse.h"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
out="$tmp/gst-mse/kweb/mse"
mkdir -p "$out"
for file in $public $private $other $sources; do
    # (KWEB_MSE_UPSTREAM: a folder that has the files already, instead of the network.)
    if [ -n "${KWEB_MSE_UPSTREAM:-}" ]; then
        cp "$KWEB_MSE_UPSTREAM/$file" "$out/$file"
    else
        curl -fsSL "$base/$file" -o "$out/$file"
    fi
done

# The AV1 parser, its names made kweb's the same way (not those of the bitstream library
# it uses, gst_av1_parser_*, GST_AV1_PARSER_*: that one is the system's), and its element
# `kwebav1parse`.
parser_out="$tmp/gst-mse/kweb/av1parse"
mkdir -p "$parser_out"
for file in $parser; do
    if [ -n "${KWEB_MSE_UPSTREAM:-}" ]; then
        cp "$KWEB_MSE_UPSTREAM/$file" "$parser_out/$file"
    else
        curl -fsSL "$parser_base/$file" -o "$parser_out/$file"
    fi
done
perl -pi -e '
    s/(?<![A-Za-z0-9])GstAV1Parse(?!r)/KwebAV1Parse/g;
    s/(?<![A-Za-z0-9])gst_av1_parse(?=_|\s*,)/kweb_av1_parse/g;
    s/(?<![A-Za-z0-9])GST_TYPE_AV1_PARSE(?![A-Z])/KWEB_TYPE_AV1_PARSE/g;
    s/(?<![A-Za-z0-9])GST_AV1_PARSE(?!R)/KWEB_AV1_PARSE/g;
    s/(?<![A-Za-z0-9])av1_parse_debug/kweb_av1_parse_debug/g;
' "$parser_out"/*
perl -0777 -pi -e 's/(G_DECLARE_\w+\s*\(\s*\w+\s*,\s*\w+\s*,\s*)GST(\s*,)/$1KWEB$2/g' "$parser_out"/*.h

perl -pi -e '
    s/(?<![A-Za-z0-9])Gst(?=MediaSource|SourceBuffer|Mse|AppendPipeline)/Kweb/g;
    s/(?<![A-Za-z0-9])gst_(?=media_source|source_buffer|mse|append_pipeline)/kweb_/g;
    s/(?<![A-Za-z0-9])GST_(?=(?:TYPE_|IS_)?(?:MEDIA_SOURCE|SOURCE_BUFFER|MSE|APPEND_PIPELINE))/KWEB_/g;
    s{<gst/mse/}{<kweb/mse/}g;
' "$out"/*
# (The macros that declare a type make its cast and check macros from two words of
# their own, of which the first is GST.)
perl -0777 -pi -e 's/(G_DECLARE_\w+\s*\(\s*\w+\s*,\s*\w+\s*,\s*)GST(\s*,)/$1KWEB$2/g' "$out"/*.h

# What meson's gnome.mkenums_simple makes of the headers.
mkenums() {
    name=$1; decorator=$2; shift 2
    (cd "$out" && glib-mkenums \
        --fhead "#pragma once\n#include <glib-object.h>\n#include <kweb/mse/mse-prelude.h>\nG_BEGIN_DECLS\n" \
        --fprod "\n/* enumerations from \"@basename@\" */\n" \
        --vhead "$decorator GType @enum_name@_get_type (void);\n#define @ENUMPREFIX@_TYPE_@ENUMSHORT@ (@enum_name@_get_type())\n" \
        --ftail "G_END_DECLS\n" "$@" > "$name.h"
    cd "$out" && glib-mkenums \
        --fhead "#ifdef HAVE_CONFIG_H\n#include \"config.h\"\n#endif\n#include \"$name.h\"\n#define C_ENUM(v) ((gint) v)\n#define C_FLAGS(v) ((guint) v)\n" \
        --fprod "\n/* enumerations from \"@basename@\" */\n#include \"@basename@\"\n" \
        --vhead "GType\n@enum_name@_get_type (void)\n{\n  static gsize gtype_id = 0;\n  static const G@Type@Value values[] = {" \
        --vprod "    { C_@TYPE@ (@VALUENAME@), \"@VALUENAME@\", \"@valuenick@\" }," \
        --vtail "    { 0, NULL, NULL }\n  };\n  if (g_once_init_enter (&gtype_id)) {\n    GType new_type = g_@type@_register_static (g_intern_static_string (\"@EnumName@\"), values);\n    g_once_init_leave (&gtype_id, new_type);\n  }\n  return (GType) gtype_id;\n}" \
        "$@" > "$name.c")
}
mkenums mse-enumtypes KWEB_MSE_API $public
mkenums mse-enumtypes-private KWEB_MSE_PRIVATE $private

if [ "${1:-}" = "--patch" ]; then
    # The difference of what is in the tree to the library as made above.
    (cd "$tmp" && ln -s "$here/gst-mse" changed && diff -ruN gst-mse changed | sed -E 's/^(--- |\+\+\+ )([^\t]+)\t.*$/\1\2/' > "$here/changes.patch" || true)
    echo "changes.patch: $(grep -c '^diff ' "$here/changes.patch") files changed"
    exit 0
fi

if [ -s "$here/changes.patch" ]; then
    patch -s -f -p1 -d "$tmp/gst-mse" < "$here/changes.patch"
fi
if [ "${1:-}" = "--check" ]; then
    diff -ruN "$tmp/gst-mse" "$here/gst-mse" > /dev/null && echo "gst-mse/ is the library at $commit with changes.patch" || { echo "gst-mse/ differs"; exit 1; }
    exit 0
fi
rm -rf "$here/gst-mse"
cp -r "$tmp/gst-mse" "$here/gst-mse"
echo "gst-mse/: made from $commit"
