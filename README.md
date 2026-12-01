<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="website/docs/public/mesh-lockup-cream.svg">
    <img alt="Mesh" src="website/docs/public/mesh-lockup-ink.svg" width="196">
  </picture>
</h1>

[![Latest release](https://img.shields.io/github/v/release/hyperpush-org/mesh-lang?label=version&color=ff5a1f&style=flat-square)](https://github.com/hyperpush-org/mesh-lang/releases)

Mesh is a statically typed language for building native services. Actors
exchange typed messages and can run on one machine or across a cluster.
The language and runtime are under active development.

## Try Mesh

[Install Mesh](https://meshlang.dev/docs/getting-started/), then create a project.
Coding agents and CI can use the [unattended installer](https://meshlang.dev/docs/getting-started/#install-for-agents-and-ci)
and the [agent documentation index](https://meshlang.dev/llms.txt).

```sh
meshc init hello
cd hello
```

Replace `main.mpl` with this program. The actor’s mailbox accepts strings.

```mesh
actor greeter() do
  receive do
    name -> println("Hello, ${name}!")
  end
end

fn main() do
  let pid :: Pid<String> = spawn(greeter)
  send(pid, "Mesh")
end
```

Build and run the program to print `Hello, Mesh!`.

```sh
meshc build .
./output
```

[Language reference](https://meshlang.dev/docs/reference/) ·
[Developer tools](https://meshlang.dev/docs/tooling/) ·
[Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
