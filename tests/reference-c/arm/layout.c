/*
 * Layout of the persistent structures as laid out by the production ARM
 * compiler (GNU Arm Embedded 8-2018-q4) with the production target and ABI
 * flags.  run.sh compiles this file to an object only; gen.py reads the
 * three data symbols and compares them with the host build and with the
 * object sizes of `config` and `current_props` in the linked images.
 */
#include <stddef.h>
#include <stdint.h>
#include "nanovna.h"
#include "layout_fields.h"

REFC_LAYOUT_DEFINE(refc_layout)
