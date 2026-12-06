
struct Id do
  n :: Int
end

fn main() do
  let q = Queue.new() |> Queue.push("first") |> Queue.push("second")
  let (front, rest) = Queue.pop(q)
  println("#{front} #{Queue.peek(rest)} #{Queue.size(q)} #{Queue.size(rest)}")
  let ids = Queue.push(Queue.new(), Id { n: 7 })
  let (id, empty) = Queue.pop(ids)
  println("#{id.n} #{Queue.is_empty(empty)}")
  let pairs = Queue.push(Queue.new(), (1.5, "x"))
  let ((f, s), _) = Queue.pop(pairs)
  println("#{f} #{s} #{q.size()}")
end
