fn drain_int(q :: Queue<Int>, acc :: List<Int>) -> List<Int> do
  if Queue.is_empty(q) do
    acc
  else
    let (front, rest) = Queue.pop(q)
    drain_int(rest, List.append(acc, front))
  end
end

fn drain_str(q :: Queue<String>, acc :: List<String>) -> List<String> do
  if Queue.is_empty(q) do
    acc
  else
    let (front, rest) = Queue.pop(q)
    drain_str(rest, List.append(acc, front))
  end
end

fn main() do
  let q0 :: Queue<Int> = Queue.new()
  let q1 = Queue.push(q0, 1)
  let q2 = Queue.push(q1, 2)
  let (v_pop, c) = Queue.pop(q2)
  let q3 = Queue.push(q1, 3)
  let q4 = Queue.push(q2, 4)
  let (f1, r1) = Queue.pop(q4)
  let q5 = Queue.push(r1, 5)
  let (f2, r2) = Queue.pop(q5)
  let q6 = Queue.push(q4, 6)

  let sq0 :: Queue<String> = Queue.new()
  let sq1 = Queue.push(sq0, "é")
  let sq2 = Queue.push(sq1, "α")
  let sq3 = Queue.push(sq1, "β")
  let (sf, srest) = Queue.pop(sq2)

  println("inv:v=#{v_pop}|a=#{Queue.size(q1)},#{Queue.peek(q1)}|b=#{Queue.size(q2)},#{Queue.peek(q2)}|c=#{Queue.size(c)},#{Queue.peek(c)}")
  println("empty:#{Queue.is_empty(q0)},#{Queue.size(q0)}|f1=#{f1},f2=#{f2}")
  println("q1=#{drain_int(q1, [])}|q2=#{drain_int(q2, [])}|c=#{drain_int(c, [])}|q3=#{drain_int(q3, [])}")
  println("q4=#{drain_int(q4, [])}|r1=#{drain_int(r1, [])}|q5=#{drain_int(q5, [])}|r2=#{drain_int(r2, [])}|q6=#{drain_int(q6, [])}")
  println("str:sf=#{sf}|sq1=#{drain_str(sq1, [])}|sq2=#{drain_str(sq2, [])}|sq3=#{drain_str(sq3, [])}|srest=#{drain_str(srest, [])}")
end
