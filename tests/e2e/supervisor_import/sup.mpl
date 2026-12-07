actor worker() do
  send(Process.whereis("observer"), "child ready")
end

pub supervisor AppSup do
  strategy: one_for_one
  child worker do
    start: fn -> spawn(worker) end
    restart: temporary
    shutdown: 100
  end
end
