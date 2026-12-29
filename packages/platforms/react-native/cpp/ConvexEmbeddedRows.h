#ifndef CONVEX_EMBEDDED_ROWS_H
#define CONVEX_EMBEDDED_ROWS_H

#include <jsi/jsi.h>

#include <string>

namespace convex_embedded {

/// docs/spec/runtime/native.yaml, Rows, Spots; docs/spec/patterns.yaml, Contained
facebook::jsi::Object value(facebook::jsi::Runtime &runtime, const facebook::jsi::Object &encoded,
                            const facebook::jsi::Object &commitTs, const std::string &marker);

}  // namespace convex_embedded

#endif
