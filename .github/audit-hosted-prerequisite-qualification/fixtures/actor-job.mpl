fn job_value(active :: Bool) -> Int do
  Timer.sleep(35)
  let _ = active and (return 37)
  0
end
fn main() do
  let task = Job.async(fn () -> job_value(true) end)
  case Job.await(task) do
    Ok(n) -> println("job #{n}")
    Err(e) -> println(e)
  end
end
