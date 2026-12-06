fn mixed(Some(a), b) -> Int = a + b
fn mixed(None, a) = a

fn pick((a, _) | (_, a), b) -> Int = a + b

fn drop_eq(_, _) -> Int = 7
fn drop_do(_, _) -> Int do
  8
end

fn outer(a :: Int) -> Int do
  let inner = fn (a :: Int) -> a + 1 end
  inner(a)
end

fn apply(x :: Int, y :: Int, f :: Fun(Int, Int) -> Int) -> Int do
  f(x, y)
end

fn main() do
  let c1 = fn Some(a), b -> a + b | None, a -> a end
  let c2 = fn (_, _) -> 9 end
  let c3 = apply(4, 5) do |a, b|
    a + b
  end
  println("#{mixed(Some(10), 20)} #{mixed(None, 30)} #{pick((1, 2), 3)} #{drop_eq(1, 2)} #{drop_do(1, 2)} #{outer(41)} #{c1(Some(2), 3)} #{c1(None, 6)} #{c2(1, 2)} #{c3}")
end
