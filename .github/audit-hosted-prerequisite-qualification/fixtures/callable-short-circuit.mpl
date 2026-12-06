fn main() do
  let accept = fn (b :: Bool) do
    println("called")
    b
  end
  let no = false and accept(true)
  let yes = true or (accept)(false)
  let take = true and accept(true)
  let other = false or (accept)(false)
  println("#{no} #{yes} #{take} #{other}")
end
