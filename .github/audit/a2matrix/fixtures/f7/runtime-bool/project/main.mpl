fn name(b :: Bool) -> String do
  if b do "yes" else "no" end
end
struct Status do
  ok :: Bool
end
fn main() do
  for needle in ["a","z"] do
    let status = Status { ok: String.contains("abc",needle) }
    let p = (status.ok, name(status.ok))
    println("#{Tuple.first(p)} #{Tuple.second(p)} #{not status.ok}")
  end
  println(name(String.contains("abc", "a")))
  println(name(String.contains("abc", "z")))
end
