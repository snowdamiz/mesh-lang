import Sub

supervisor RootSup do
  strategy: one_for_one
  child sub do
    start: fn -> spawn(Sub.ChildSup) end
    restart: temporary
    shutdown: 100
  end
end

actor observer() do
  receive do
    "start" -> ()
    _ -> panic("unexpected start message")
    after 3000 -> panic("start message did not arrive")
  end
  let _ = spawn(RootSup)
  receive do
    "nested child ready" -> println("nested child ready")
    _ -> panic("unexpected child message")
    after 3000 -> panic("nested child did not report ready")
  end
end

fn main() do
  let observer_pid = spawn(observer)
  Process.register("observer", observer_pid)
  send(observer_pid, "start")
  while Process.whereis("observer") == observer_pid do
    Timer.sleep(1)
  end
end
