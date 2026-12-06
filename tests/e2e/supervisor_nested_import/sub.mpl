actor worker(message :: String) do
  send(Process.whereis("observer"), message)
end

pub supervisor ChildSup do
  strategy: one_for_one
  child worker do
    start: fn -> spawn(worker, "nested child ready") end
    restart: temporary
    shutdown: 100
  end
end
