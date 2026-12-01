#include "wdconv.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

int main(void) {
    assert(wdconv_abi_version() == WDCONV_ABI_VERSION);

    WdconvOptions *opts = wdconv_options_new();
    assert(opts != NULL);

    assert(wdconv_options_set_title(opts, "C Smoke Book") == 0);
    assert(wdconv_options_set_author(opts, "C Consumer") == 0);
    assert(wdconv_options_set_language(opts, "en") == 0);
    assert(wdconv_options_set_raw_policy(opts, "strip") == 0);

    const char *md = "# Hello from C\n\nConverted via `wdconv_convert_bytes`.\n";
    WdconvBuffer buf = {0};
    int32_t rc = wdconv_convert_bytes(
        opts,
        (const uint8_t *)md,
        strlen(md),
        "markdown",
        "epub",
        &buf
    );
    assert(rc == 0);
    assert(buf.data != NULL);
    assert(buf.len > 4);
    assert(buf.data[0] == 'P' && buf.data[1] == 'K' && buf.data[2] == 0x03 && buf.data[3] == 0x04);
    assert(wdconv_last_error() == NULL);

    wdconv_buffer_free(buf);
    wdconv_options_free(opts);
    wdconv_options_free(NULL);

    printf("c_smoke: OK (%zu bytes EPUB)\n", (size_t)buf.len);
    return 0;
}
