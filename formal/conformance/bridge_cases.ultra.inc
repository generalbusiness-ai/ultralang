fn constant_word () -> i64 effects(pure)
  return -17
end

fn shift_origin (x:i64) -> i64 effects(pure)
  return x - 37
end

fn subtract_words (x:i64, y:i64) -> i64 effects(pure)
  return x - y
end

fn preserve_copy (x:i64, y:i64) -> i64 effects(pure)
  saved = x
  x += y
  return saved - x
end

fn rewrite_slots (x:i64, y:i64) -> i64 effects(pure)
  x += y
  x -= 7
  y += x
  return x - y
end
