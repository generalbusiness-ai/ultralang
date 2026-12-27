use compiler/checked_bridge

// This executable includes the very same definitions it compiles through
// UltraEnv. The first two words are native and VM observations. Lean
// independently decodes, checks and evaluates the rest of each line.
fn _emit_projection (u:UltraEnv, name:str, inputs:Vec<i64>, native, vm) -> i64 effects(io,state)
  f = map_get_i64 u.fn_map name.ptr name.len (-1)
  program = checked_core_project u f inputs
  if program == 0; return 0; end
  line = fmt "{native} {vm}"
  for i in 0..program.len
    bytes_push_u8 line ' '
    bytes_push_i64 line program[i]
  end
  println line
  return 1
end

fn main () effects(io,state,trap)
  src = file_read (arg 0)
  u = ultra_new
  if src == 0 || !(ultra_compile u src.ptr src.len); return 1; end
  inputs = vec_new<i64>
  if !(_emit_projection u "constant_word" inputs (constant_word) (ultra_call0 u "constant_word" 13)); return 2; end
  values = vec_new<i64>
  vec_push values (-9223372036854775808); vec_push values (-2147483649)
  vec_push values (-1); vec_push values 0; vec_push values 1
  vec_push values 37; vec_push values 2147483648; vec_push values 9223372036854775807
  for x in values
    vec_clear inputs; vec_push inputs x
    if !(_emit_projection u "shift_origin" inputs (shift_origin x) (ultra_call1 u "shift_origin" 12 x)); return 3; end
    vec_push inputs 0
    for y in values
      inputs[1] = y
      if !(_emit_projection u "subtract_words" inputs (subtract_words x y) (ultra_call2 u "subtract_words" 14 x y)); return 4; end
      if !(_emit_projection u "preserve_copy" inputs (preserve_copy x y) (ultra_call2 u "preserve_copy" 13 x y)); return 5; end
      if !(_emit_projection u "rewrite_slots" inputs (rewrite_slots x y) (ultra_call2 u "rewrite_slots" 13 x y)); return 6; end
    end
  end
  return 0
end
