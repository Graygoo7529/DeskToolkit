import type { ReactNode } from "react";
import { PointerSortable, moveItem, type SortableLayout } from "@desktoolkit/ui";

export { moveItem };

export default function SortableList<T extends { id: string }>({
  items,
  className,
  disabled,
  layout = "vertical",
  handleOnly = false,
  label,
  onReorder,
  render,
}: {
  items: T[];
  className: string;
  disabled?: boolean;
  layout?: SortableLayout;
  handleOnly?: boolean;
  label: (item: T) => string;
  onReorder: (ids: string[]) => void;
  render: (item: T) => ReactNode;
}) {
  return (
    <PointerSortable
      items={items}
      getKey={(item) => item.id}
      label={label}
      className={className}
      layout={layout}
      disabled={disabled}
      handleOnly={handleOnly}
      onReorder={onReorder}
      render={(item) => render(item)}
    />
  );
}
