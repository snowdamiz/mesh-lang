fn choose(Some(f), x :: Int) -> Int = f(x)
fn choose(None, x) = x

fn nested(f :: Fun(Int) -> Int) -> Int do
  let inner = fn (f :: Fun(Int) -> Int) -> (f)(4) end
  inner(f)
end

fn with_wildcard(_, f :: Fun(Int) -> Int) -> Int = f(3)

fn main() do
  let step = fn (n :: Int) -> n + 2 end
  println("#{choose(Some(step), 6)} #{choose(None, 9)} #{nested(step)} #{with_wildcard(0, step)}")
end
