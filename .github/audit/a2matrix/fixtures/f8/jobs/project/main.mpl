fn fmt_int(r :: Result<Int, String>) -> String do
  case r do
    Ok(n) -> "ok:#{n}"
    Err(e) -> "err:#{e}"
  end
end

fn main() do
  let first = Job.async(fn () -> 1 end)
  let second = Job.async(fn () -> 2 end)
  println("first=#{fmt_int(Job.await(first))}")
  println("second=#{fmt_int(Job.await_timeout(second, 3000))}")
  let mapped = Job.map([1, 2, 3], fn (x) -> x * 10 end)
  println("map=#{String.join(List.map(mapped, fn (r) -> fmt_int(r) end), ",")}")
  let empty :: List<Int> = []
  println("empty_len=#{List.length(Job.map(empty, fn (x) -> x + 1 end))}")
end
