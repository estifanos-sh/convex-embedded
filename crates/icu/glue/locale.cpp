// Locales as V8 14.9 reads them from ICU (`src/objects/intl-objects.cc`): canonical language
// tags, each service's available locales, and the extension values ICU accepts. V8 builds a
// service's whole set of available locales at its first use, opening every locale's bundle to
// validate it; here one candidate's membership is decided by the same test over the locales that
// could produce it, so only their bundles are read.

#include <string.h>

#include <algorithm>
#include <memory>
#include <string>
#include <vector>

#include "glue.h"
#include "unicode/coll.h"
#include "unicode/localebuilder.h"
#include "unicode/locid.h"
#include "unicode/numsys.h"
#include "unicode/plurrule.h"
#include "unicode/strenum.h"
#include "unicode/uenum.h"
#include "unicode/uloc.h"
#include "unicode/ures.h"
#include "unicode/udata.h"

namespace {

enum Service { COLLATOR = 1, NUMBER = 2, DATE = 4, PLURAL = 8, LIST = 16, SEGMENTER = 32 };

std::string tag(const icu::Locale &locale) {
    UErrorCode status = U_ZERO_ERROR;
    std::string out = locale.toLanguageTag<std::string>(status);
    return U_SUCCESS(status) ? out : std::string();
}

/** `ValidateResource`: the locale's own bundle (or its parent's, without country, then without
 * script) holds `key`. */
bool validates(const icu::Locale &locale, const char *path, const char *key) {
    bool result = false;
    UErrorCode status = U_ZERO_ERROR;
    UResourceBundle *bundle = ures_open(path, locale.getName(), &status);
    if (bundle != nullptr && status == U_ZERO_ERROR) {
        if (key == nullptr) {
            result = true;
        } else {
            UResourceBundle *found = ures_getByKey(bundle, key, nullptr, &status);
            result = found != nullptr && status == U_ZERO_ERROR;
            ures_close(found);
        }
    }
    ures_close(bundle);
    if (!result) {
        if (locale.getCountry()[0] != '\0' && locale.getScript()[0] != '\0') {
            std::string without(locale.getLanguage());
            without.append("-").append(locale.getScript());
            return validates(icu::Locale(without.c_str()), path, key);
        }
        if (locale.getCountry()[0] != '\0' || locale.getScript()[0] != '\0') {
            return validates(icu::Locale(locale.getLanguage()), path, key);
        }
    }
    return result;
}

/** `RemoveLocaleScriptTag`: `xx-Yyyy-ZZ` as `xx-ZZ`, or "" for a locale without a script. */
std::string shortened(const std::string &name) {
    icu::Locale locale = icu::Locale::createCanonical(name.c_str());
    const char *script = locale.getScript();
    if (script == nullptr || script[0] == '\0') return std::string();
    std::string out = icu::Locale(locale.getLanguage(), locale.getCountry()).getName();
    std::replace(out.begin(), out.end(), '_', '-');
    return out;
}

/** The locales ICU lists for a service, written as V8 writes them before it builds its set. */
std::vector<std::string> listed(int service) {
    std::vector<std::string> out;
    UErrorCode status = U_ZERO_ERROR;
    if (service == COLLATOR) {
        int32_t count = 0;
        const icu::Locale *locales = icu::Collator::getAvailableLocales(count);
        for (int32_t at = 0; at < count; at++) out.push_back(tag(locales[at]));
        return out;
    }
    if (service == PLURAL) {
        std::unique_ptr<icu::StringEnumeration> locales(icu::PluralRules::getAvailableLocales(status));
        int32_t length = 0;
        const char *locale = nullptr;
        while (U_SUCCESS(status) && (locale = locales->next(&length, status)) != nullptr) {
            std::string name(locale);
            if (length > 3) std::replace(name.begin(), name.end(), '_', '-');
            out.push_back(name);
        }
        return out;
    }
    UEnumeration *locales = uloc_openAvailableByType(ULOC_AVAILABLE_WITH_LEGACY_ALIASES, &status);
    const char *locale = nullptr;
    while (U_SUCCESS(status) && (locale = uenum_next(locales, nullptr, &status)) != nullptr) {
        std::string name(locale);
        std::replace(name.begin(), name.end(), '_', '-');
        if (name == "en-US-POSIX") name = "en-US-u-va-posix";
        out.push_back(name);
    }
    uenum_close(locales);
    return out;
}

/** Whether `BuildLocaleSet` keeps a listed locale for a service. */
bool kept(int service, const std::string &name) {
    const char *path = nullptr;
    const char *key = nullptr;
    switch (service) {
        case COLLATOR:
            path = U_ICUDATA_NAME U_TREE_SEPARATOR_STRING "coll";
            break;
        case NUMBER:
            key = "NumberElements";
            break;
        case DATE:
            key = "calendar";
            break;
        case LIST:
            key = "listPattern";
            break;
        default:
            return true;
    }
    if (validates(icu::Locale(name.c_str()), path, key)) return true;
    return name == "nb" && validates(icu::Locale("no"), path, key);
}

}  // namespace

U_CDECL_BEGIN

/** `ValidateAndCanonicalizeUnicodeLocaleId` past its structural check and its fast path: the
 * canonical tag of a lower-cased, structurally valid one, or "" where V8 throws. */
UErrorCode icu_canonical(const char *text, IcuBytes *answer) {
    std::string lower(text);
    std::transform(lower.begin(), lower.end(), lower.begin(),
                   [](char c) { return c >= 'A' && c <= 'Z' ? static_cast<char>(c - 'A' + 'a') : c; });
    convex::Out out;
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(lower, status);
    if (U_SUCCESS(status) && !locale.isBogus()) {
        locale = icu::LocaleBuilder().setLocale(locale).build(status);
        locale.canonicalize(status);
    }
    if (U_SUCCESS(status) && !locale.isBogus()) {
        std::string canonical = locale.toLanguageTag<std::string>(status);
        out.text(U_SUCCESS(status) ? canonical : std::string());
    } else {
        out.text("");
    }
    out.release(answer);
    return U_ZERO_ERROR;
}

/** Whether `candidate` is in the available locales V8 builds for `service`. */
int32_t icu_available(int32_t service, const char *candidate) {
    std::string wanted(candidate);
    for (const std::string &name : listed(service)) {
        if ((name == wanted || shortened(name) == wanted) && kept(service, name)) return 1;
    }
    return 0;
}

/** `IsValidNumberingSystem`. */
int32_t icu_numbering_valid(const char *name) {
    if (strcmp(name, "native") == 0 || strcmp(name, "traditio") == 0 || strcmp(name, "finance") == 0) {
        return 0;
    }
    UErrorCode status = U_ZERO_ERROR;
    std::unique_ptr<icu::NumberingSystem> system(icu::NumberingSystem::createInstanceByName(name, status));
    return U_SUCCESS(status) && system != nullptr && !system->isAlgorithmic() ? 1 : 0;
}

U_CDECL_END
