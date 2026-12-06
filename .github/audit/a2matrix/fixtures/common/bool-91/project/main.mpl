fn mark(label :: String, b :: Bool) -> Bool do
  println(label)
  b
end
fn main() do
  println("#{false and mark("skip-and", true)}")
  println("#{true or mark("skip-or", false)}")
  println("#{true and mark("take-and", false)}")
  println("#{false or mark("take-or", true)}")
end
