fn choose(c :: Bool) -> (Int, String) do
  if c do
    (1, "one")
  else
    (2, "two")
  end
end

fn via_case(n :: Int) -> (Int, Int) do
  case n do
    0 -> (0, 0)
    _ -> (n, n*n)
  end
end

fn identity(p :: (Int, String)) -> (Int, String) do
  let (n, s) = p
  (n, s)
end

fn call_choose(f :: Fun(Bool) -> (Int, String), c :: Bool) -> (Int, String) do
  identity(f(c))
end

fn call_pair(f :: Fun((Int, String)) -> (Int, String), p :: (Int, String)) -> (Int, String) do
  f(p)
end

fn main() do
  for c in [true, false] do
    let p = choose(c)
    println("if #{Tuple.first(p)} #{Tuple.second(p)}")
    let v = call_choose(choose, c)
    let q = call_pair(identity, v)
    println("indirect #{Tuple.first(q)} #{Tuple.second(q)}")
    let w = call_pair(fn x -> identity(x) end, p)
    println("closure #{Tuple.first(w)} #{Tuple.second(w)}")
  end
  for n in [0,3,-2] do
    let (a,b) = via_case(n)
    println("case #{a} #{b}")
  end
end
