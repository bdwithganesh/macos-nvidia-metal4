/*
 * Compile check for the public headers. Not linked, not shipped.
 *
 *   clang -std=c99 -fsyntax-only -I shims/include shims/tests/include_all.c
 *   clang++ -std=c++17 -fsyntax-only -I shims/include -x c++ shims/tests/include_all.c
 *
 * Identical include list to the C++ build; the guards must work in both.
 */

#include "nv_common.h"
#include "nv_gsp_fw.h"
#include "nv_gsp_control.h"
#include "nv_gsp_mem.h"
#include "nv_gsp_va.h"
#include "nv_gsp_fifo.h"
#include "nv_gsp_display.h"
#include "nv_gsp_video.h"
#include "nv_mtl_air.h"
#include "nv_mtl_caps.h"
#include "nv_accel.h"
#include "nv_display.h"

/* One use per header: forces the compiler to see the declaration, not just the
 * include. Addresses are never taken at runtime; this file is syntax only. */
void nv_header_use(void)
{
    nv_abi abi;
    nv_gsp_fw_package pkg;
    nv_gsp_control_header ctl;
    nv_gsp_mem_object mem;
    nv_gsp_va_window_plan va;
    nv_gsp_fifo_host_plan fifo;
    nv_gsp_display_edid edid;
    nv_gsp_video_addrs video;
    nv_mtl_air_function fn;
    nv_mtl_caps_capabilities caps;
    nv_accel_property prop;
    nv_display_mode_info mode;

    (void)abi; (void)pkg; (void)ctl; (void)mem; (void)va; (void)fifo;
    (void)edid; (void)video; (void)fn; (void)caps; (void)prop; (void)mode;
}
