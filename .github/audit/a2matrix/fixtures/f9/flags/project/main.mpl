from Flags import drop_false_prefix
fn main() do
  println("${List.length(drop_false_prefix([]))}")
  println("${List.length(drop_false_prefix([false,false,true,false]))}")
  println("${List.length(drop_false_prefix([false,false]))}")
end
