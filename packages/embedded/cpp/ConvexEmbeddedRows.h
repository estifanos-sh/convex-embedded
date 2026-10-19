#ifndef CONVEX_EMBEDDED_ROWS_H
#define CONVEX_EMBEDDED_ROWS_H

#include <jsi/jsi.h>

#include <string>

namespace convex_embedded {

/// Walks a page's rows (`Rows.built`) into documents built straight in the runtime: `names` are
/// the rows' field names joined by NUL, `rows` the `Uint8Array` the store answered. Throws the
/// walk's refusal as a `jsi::JSError`.
facebook::jsi::Object docs(facebook::jsi::Runtime &runtime, const std::string &names,
                           const facebook::jsi::Object &rows,
                           const facebook::jsi::Object &commitTs);

}  // namespace convex_embedded

#endif
