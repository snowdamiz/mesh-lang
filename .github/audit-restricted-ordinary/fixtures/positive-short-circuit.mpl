fn mark(value :: Bool) -> Bool do
  println("effect")
  value
end
fn pick(:ready, flag :: Bool) when flag and true = 1
fn pick(:ready, _) = 2
fn pick(_, _) = 0
fn early(flag :: Bool) -> Int do
  let _ = flag && (return 42)
  7
end
fn main() do
  let bare = fn :ready, flag when flag or false -> 1 | :ready, _ -> 2 | _, _ -> 0 end
  let paren = fn (:ready, flag) when flag || false -> 1 | (:ready, _) -> 2 | (_, _) -> 0 end
  println("#{pick(:ready,true)} #{pick(:ready,false)} #{pick(:waiting,true)}")
  println("#{bare(:ready,true)} #{bare(:ready,false)} #{bare(:waiting,true)}")
  println("#{paren(:ready,true)} #{paren(:ready,false)} #{paren(:waiting,true)}")
  println("#{false and mark(true)} #{false && mark(true)}")
  println("#{true or mark(false)} #{true || mark(false)}")
  println("#{true and mark(true)}")
  println("#{early(false)} #{early(true)}")
end
