// Test-only ABI oracle. No dependency on Rust frame-pointer choices or values
// of callee-saved registers while the core is executing. Rust serializes probes.
// Wrapper: x0 -> four public args, x1 -> private cell, x2=op, x3 -> observation.
.data
.p2align 3
L_temp_frame_observation:
    .quad 0

.text
.p2align 2
.globl _ultra_temp_artifact_frame_call
_ultra_temp_artifact_frame_call:
    stp x29, x30, [sp, #-16]!
    mov x29, sp
    adrp x10, L_temp_frame_observation@PAGE
    str x3, [x10, L_temp_frame_observation@PAGEOFF]
    str x29, [x3]
    adr x10, L_temp_frame_after_core
    str x10, [x3, #8]
    sub x10, sp, #16
    str x10, [x3, #16]
    mov x9, x0
    mov x4, x1
    mov x5, x2
    ldp x0, x1, [x9]
    ldp x2, x3, [x9, #16]
    bl _ultra_temp_artifact_core
L_temp_frame_after_core:
    adrp x10, L_temp_frame_observation@PAGE
    ldr x9, [x10, L_temp_frame_observation@PAGEOFF]
    str xzr, [x10, L_temp_frame_observation@PAGEOFF]
    str x29, [x9, #56]
    mov x10, sp
    str x10, [x9, #64]
    ldp x29, x30, [sp], #16
    ret

.p2align 2
.globl _ultra_temp_artifact_frame_finish
_ultra_temp_artifact_frame_finish:
    stp x29, x30, [sp, #-16]!
    mov x29, sp
    adrp x12, L_temp_frame_observation@PAGE
    ldr x12, [x12, L_temp_frame_observation@PAGEOFF]
    // Inspect the CORE frame, not this callback's own correctly linked frame.
    ldr x9, [x29]
    str x9, [x12, #24]
    ldp x10, x11, [x9]
    stp x10, x11, [x12, #32]
    add x9, sp, #16
    str x9, [x12, #48]
    // Do real checked writes + fchmod, then let the production core fstat/close.
    bl _ultra_temp_artifact_frame_payload
    ldp x29, x30, [sp], #16
    ret
