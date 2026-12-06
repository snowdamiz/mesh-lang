service Writer do
  fn init(start :: Int) -> Int do
    start
  end
  cast Flush(reason :: String) do |flushed|
    println("flush: #{reason}")
    flushed + 1
  end
end
fn main() do
  let writer = Writer.start(0)
  Timer.apply_after(40, fn () -> Writer.flush(writer, "timer") end)
  Timer.sleep(200)
end
