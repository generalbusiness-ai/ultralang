use compiler/checkedcore

// Read one signed-word vector per line. A blank line is the empty vector.
// Accumulate negative literals directly so min_i64 needs no special case.
fn main () effects(io)
  input:bytes = file_read (arg_ptr 0) (arg_len 0)
  if input == 0; return 1; end
  program = vec_new 128
  index = 0
  pos = 0
  while pos < input.len
    vec_clear program
    while pos < input.len && input[pos] != 10
      negative = input[pos] == '-'
      if negative; pos += 1; end
      first = pos
      value = 0
      while pos < input.len && input[pos] >= '0' && input[pos] <= '9'
        digit = input[pos] - '0'
        value = value * 10 + (if negative then -digit else digit end)
        pos += 1
      end
      if pos == first; return 2; end
      vec_push program value
      if pos < input.len && input[pos] == ' '; pos += 1; end
    end
    if pos == input.len; return 3; end
    pos += 1
    actual = checked_core_verify program
    println "{index} {actual}"
    index += 1
  end
  return 0
end
