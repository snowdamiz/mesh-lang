from Sup import AppSup

actor observer() do
  receive do
    "start" -> ()
    _ -> panic("unexpected start message")
  end
  let supervisor_pid = spawn(AppSup)
  Process.monitor(supervisor_pid, "supervisor exited")
  receive do
    "child ready" -> ()
    _ -> panic("supervisor did not start its child")
    after 3000 -> panic("child did not report ready")
  end
  receive do
    "supervisor exited" -> panic("returned PID was not the running supervisor")
    _ -> panic("unexpected second message")
    after 200 -> println("child ready; supervisor running")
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
