fn main() do
  Timer.apply_after(30, fn () do
    if true and not false do
      println("callback")
    end
  end)
  Timer.sleep(180)
  println("complete")
end
