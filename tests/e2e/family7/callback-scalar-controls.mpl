fn scale(f :: Float) -> Float do
  f*2.0
end
fn describe(s :: String) -> Int do
  String.length(s)
end
fn main() do
  let floats = List.map([1.5,2.5],scale)
  let lengths = List.map(["x","abc"],describe)
  let tagged = List.map([true,false],fn v -> if v do 1 else 0 end end)
  println("#{floats}")
  println("#{lengths}")
  println("#{tagged}")
  let empty :: List<Int> = []
  println("#{List.length(List.map(empty,fn n -> n+1 end))}")
end
