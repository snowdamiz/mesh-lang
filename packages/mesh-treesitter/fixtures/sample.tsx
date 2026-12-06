import { Label } from "./label";
type Props = { title: string };
const icon: string = "⭐";
export function Panel(props: Props) {
  return <Label>{decorate(icon, props.title)}</Label>;
}
