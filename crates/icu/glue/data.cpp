// ICU's data, an item at a time: the patched loader (`udata.cpp`, `convex-embedded.patch`) asks
// here for every item of ICU's own data by its full name. The device's pack answers it as the
// entry `icu/<name>` (`convex_icu_read`, `src/data.rs`), resident from the first open until ICU is
// torn down (`icu_close`), since ICU's caches keep pointers into it for as long as they live.

#include "glue.h"
#include "udatamem.h"

U_CDECL_BEGIN

const DataHeader *convex_icu_item(const char *name, int32_t *length, UErrorCode *status) {
    const void *item = convex_icu_read(name, length);
    if (item == nullptr && *length < 0) {
        *status = U_MISSING_RESOURCE_ERROR;
    }
    return static_cast<const DataHeader *>(item);
}

void icu_close(void) {
    u_cleanup();
}

U_CDECL_END
