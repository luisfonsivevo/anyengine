/* Exports the inline functions of quickjs.h that anyengine calls. */
#include "quickjs.h"
void anyengine_JS_FreeValue(JSContext *ctx, JSValue v) { JS_FreeValue(ctx, v); }
