export interface BadgeProps {
  caption: string;
}

export function Badge(props: BadgeProps) {
  return <strong>{props.caption}</strong>;
}
