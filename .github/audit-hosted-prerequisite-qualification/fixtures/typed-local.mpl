fn main() do
  let bump = fn (n :: Int) -> n + 1 end
  println("#{bump(1)}")
end
