import { Badge } from "./badge";
const title = "🌿";
export function Card({ name }) {
  return <Badge title={title}>{decorate(name)}</Badge>;
}
