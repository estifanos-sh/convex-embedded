// ICU's data, an item at a time: the patched loader (`udata.cpp`, `convex-embedded.patch`) asks
// here for every item of ICU's own data by its full name. The index (`items.inc`) says whether
// Convex's dataset holds the item; the first open reads it from the device's pack as the entry
// `icu/<tree>/<name>` (`convex_icu_read`, `src/data.rs`), and it stays resident until ICU is torn
// down (`icu_close`), since ICU's caches keep pointers into it for as long as they live.

#include <string.h>

#include "glue.h"
#include "udatamem.h"
#include "mutex.h"
#include "umutex.h"

namespace {

struct Item {
    const char *name;
    uint32_t length;
};

#include "items.inc"

constexpr int32_t COUNT = static_cast<int32_t>(sizeof(ITEMS) / sizeof(ITEMS[0]));

const void *resident[COUNT];
icu::UMutex held;

/** The index of `name` with its package (`icudt77l/`) read as `icu/`, or -1. */
int32_t find(const char *name) {
    const char *slash = strchr(name, '/');
    if (slash == nullptr) {
        return -1;
    }
    char entry[96] = "icu";
    size_t rest = strlen(slash);
    if (rest + 4 > sizeof(entry)) {
        return -1;
    }
    memcpy(entry + 3, slash, rest + 1);
    int32_t low = 0;
    int32_t high = COUNT;
    while (low < high) {
        int32_t middle = low + (high - low) / 2;
        int order = strcmp(ITEMS[middle].name, entry);
        if (order == 0) {
            return middle;
        }
        if (order < 0) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return -1;
}

}  // namespace

U_CDECL_BEGIN

const DataHeader *convex_icu_item(const char *name, int32_t *length, UErrorCode *status) {
    int32_t at = find(name);
    if (at < 0) {
        return nullptr;
    }
    const Item &item = ITEMS[at];
    icu::Mutex lock(&held);
    if (resident[at] == nullptr) {
        resident[at] = convex_icu_read(item.name, item.length);
        if (resident[at] == nullptr) {
            *status = U_MISSING_RESOURCE_ERROR;
            return nullptr;
        }
    }
    *length = static_cast<int32_t>(item.length);
    return static_cast<const DataHeader *>(resident[at]);
}

const char *icu_digest(void) {
    return CONVEX_ICU_DATA_DIGEST;
}

void icu_close(void) {
    u_cleanup();
    icu::Mutex lock(&held);
    memset(resident, 0, sizeof(resident));
}

U_CDECL_END
