fn inv(b :: Bool) -> Bool = !b
fn val() = 2
fn main() do
  println("#{true or false |> inv} #{true or (false |> inv)}")
  println("#{true or false and false} #{(true or false) and false}")
  println("#{false and true == false} #{(false and true)==false}")
  println("#{false == 2<3}")
  println("#{1+2*3} #{(1+2)*3}")
  println("#{not (1==2)} #{-val()} #{-(val())}")
end
