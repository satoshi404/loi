/* Small wrapper around sapp_run so the Loi side can pass plain callbacks. */
#include "sokol_app.h"

void sokol_window_run(void (*init)(void), void (*frame)(void)) {
    sapp_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.init_cb = init;
    desc.frame_cb = frame;
    desc.width = 640;
    desc.height = 480;
    desc.window_title = "Loi Sokol Window";
    sapp_run(&desc);
}
