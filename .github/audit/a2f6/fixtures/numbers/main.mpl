fn show_r(r :: Result<Int, String>) -> String do
  case r do
    Ok(v) -> "Ok(#{v})"
    Err(_) -> "Err"
  end
end

fn show_exact(r :: Result<Int, String>) -> String do
  case r do
    Ok(v) -> "Ok(#{v})"
    Err(e) -> "Err(#{e})"
  end
end

fn main() do
  let max_i = 9223372036854775807
  let min_i = -9223372036854775808
  let inf = 1.0 / 0.0
  let ninf = -1.0 / 0.0
  let nan = 0.0 / 0.0
  println("special:#{inf}|#{ninf}|#{nan}|#{0.0 == -0.0}|#{inf != 1.0 / -0.0}")
  println("edge:#{Float.to_int(9223372036854774784.0)}|#{Float.to_int(9223372036854775808.0)}|#{Float.to_int(-9223372036854775808.0)}|#{Float.to_int(-9223372036854777856.0)}")
  println("format:#{1.5}|#{2.0}|#{1.0e15}|#{1.0e16}|#{1.0e-4}|#{9.9e-5}|#{1.5e-7}|#{Float.to_string(0.0)}|#{Float.to_string(-0.0)}")
  println("ties:#{Int.to_float(9007199254740992) == 9007199254740992.0}|#{Int.to_float(9007199254740993) == 9007199254740992.0}|#{Float.from(9007199254740995) == 9007199254740996.0}")
  println("remainder:#{7.0 % 4.0}|#{-7.0 % 4.0}|#{7.0 % -4.0}|#{1.0 % 0.0}")
  println("round:#{Math.round(2.5)}|#{Math.round(-2.5)}|#{Math.abs(min_i)}")
  println("minmax:#{Math.min(nan, 2.0)}|#{Math.min(2.0, nan)}|#{Math.max(nan, 2.0)}|#{Math.max(2.0, nan)}|#{Math.min(nan, nan)}|#{Math.max(nan, nan)}")
  println("zero ties:#{Math.min(-0.0, 0.0) == 0.0}|#{Math.max(0.0, -0.0) == 0.0}")
  println("ADD:#{show_r(Checked.add(1, 2))}|#{show_r(Checked.add(max_i, 0))}|#{show_r(Checked.add(max_i, -1))}|#{show_r(Checked.add(min_i, 1))}|#{show_r(Checked.add(max_i, 1))}|#{show_r(Checked.add(min_i, -1))}")
  println("SUB:#{show_r(Checked.sub(2, 1))}|#{show_r(Checked.sub(min_i, 0))}|#{show_r(Checked.sub(max_i, max_i))}|#{show_r(Checked.sub(min_i, 1))}|#{show_r(Checked.sub(max_i, -1))}|#{show_r(Checked.sub(0, min_i))}")
  println("MUL:#{show_r(Checked.mul(2, 3))}|#{show_r(Checked.mul(max_i, 0))}|#{show_r(Checked.mul(max_i, 1))}|#{show_r(Checked.mul(min_i, 1))}|#{show_r(Checked.mul(max_i, 2))}|#{show_r(Checked.mul(min_i, -1))}|#{show_r(Checked.mul(min_i, 2))}")
  println("DIV:#{show_r(Checked.div(-7, 2))}|#{show_r(Checked.div(7, -2))}|#{show_r(Checked.div(-7, -2))}|#{show_r(Checked.div(min_i, 1))}|#{show_r(Checked.div(min_i, 2))}|#{show_r(Checked.div(1, 0))}|#{show_r(Checked.div(0, 0))}|#{show_r(Checked.div(min_i, -1))}")
  println("ABS:#{show_r(Checked.abs(-5))}|#{show_r(Checked.abs(5))}|#{show_r(Checked.abs(0))}|#{show_r(Checked.abs(-9223372036854775807))}|#{show_r(Checked.abs(min_i))}")
  println("MULDIV:#{show_r(Checked.mul_div(max_i, 2, 2, :toward_zero))}|#{show_r(Checked.mul_div(min_i, -1, 2, :toward_zero))}|#{show_r(Checked.mul_div(max_i, max_i, max_i, :toward_zero))}|#{show_r(Checked.mul_div(1, 1, 0, :floor))}|#{show_r(Checked.mul_div(max_i, 2, 1, :toward_zero))}|#{show_r(Checked.mul_div(min_i, -1, 1, :toward_zero))}")
  println("RND_P25:#{show_r(Checked.mul_div(5, 1, 2, :toward_zero))}|#{show_r(Checked.mul_div(5, 1, 2, :floor))}|#{show_r(Checked.mul_div(5, 1, 2, :ceil))}|#{show_r(Checked.mul_div(5, 1, 2, :half_away_from_zero))}|#{show_r(Checked.mul_div(5, 1, 2, :half_even))}")
  println("RND_N25:#{show_r(Checked.mul_div(-5, 1, 2, :toward_zero))}|#{show_r(Checked.mul_div(-5, 1, 2, :floor))}|#{show_r(Checked.mul_div(-5, 1, 2, :ceil))}|#{show_r(Checked.mul_div(-5, 1, 2, :half_away_from_zero))}|#{show_r(Checked.mul_div(-5, 1, 2, :half_even))}")
  println("BAD_MODE:#{show_exact(Checked.mul_div(4, 1, 2, :half_even))}|#{show_exact(Checked.mul_div(4, 1, 2, :bogus))}|#{show_exact(Checked.rescale(10, 1, 1, :half_even))}|#{show_exact(Checked.rescale(10, 1, 1, :bogus))}")
  println("RESCALE_A:#{show_r(Checked.rescale(123, 2, 3, :toward_zero))}|#{show_r(Checked.rescale(123, 2, 2, :toward_zero))}|#{show_r(Checked.rescale(125, 2, 1, :half_even))}|#{show_r(Checked.rescale(135, 2, 1, :half_even))}|#{show_r(Checked.rescale(125, 2, 1, :half_away_from_zero))}")
  println("RESCALE_ERR:#{show_r(Checked.rescale(max_i, 0, 1, :toward_zero))}|#{show_r(Checked.rescale(123, -1, 2, :toward_zero))}|#{show_r(Checked.rescale(123, 2, -1, :toward_zero))}")
  let a = 4294967295
  let b = 4294967297
  println("MAX_HALF:#{show_r(Checked.mul_div(a, b, 2, :toward_zero))}|#{show_r(Checked.mul_div(a, b, 2, :floor))}|#{show_r(Checked.mul_div(a, b, 2, :ceil))}|#{show_r(Checked.mul_div(a, b, 2, :half_away_from_zero))}|#{show_r(Checked.mul_div(a, b, 2, :half_even))}")
  let c = -274177
  let d = 67280421310721
  println("MIN_HALF:#{show_r(Checked.mul_div(c, d, 2, :toward_zero))}|#{show_r(Checked.mul_div(c, d, 2, :ceil))}|#{show_r(Checked.mul_div(c, d, 2, :half_even))}|#{show_r(Checked.mul_div(c, d, 2, :floor))}|#{show_r(Checked.mul_div(c, d, 2, :half_away_from_zero))}")

  println("json:#{Json.encode(json { v: nan })}|#{Json.encode(inf)}|#{Json.encode(ninf)}")
end
