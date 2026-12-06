logic do
  pub theorem two() do 2 == 2 end
  proof two do refl end
  pub theorem both(n :: Nat, first :: n == n, m :: Nat, second :: m == m) do n == n end
  proof both do exact first end
end
struct Box<T> do
  witness :: T
  number :: Int
end
fn evidence(label :: String) -> Proof<NatEq<2, 2>> do
  println(label)
  two
end
fn make(label :: String) -> Box<Proof<NatEq<2, 2>>> do
  Box { witness: evidence(label), number: 42 }
end
fn consume(witness :: Proof<NatEq<2, 2>>) -> Int = 42
fn through(f :: Fun() -> Proof<NatEq<2, 2>>) -> Int = consume(f())
fn pair(x :: (Proof<NatEq<2, 2>>, Int)) -> Int do
  let (_, number) = x
  number
end
fn main() do
  println("${consume(both(2, make("first").witness, 2, evidence("second")))}")
  let b = make("third")
  println("${consume(b.witness)}")
  println("${b.number}")
  println("${pair((evidence("fourth"), 5))}")
  println("${through(fn() -> evidence("fifth") end)}")
end
