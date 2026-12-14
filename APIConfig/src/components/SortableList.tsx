import type { ReactNode } from 'react'
import { PointerSortable, moveItem } from '@desktoolkit/ui'

export { moveItem }

export default function SortableList<T extends { name: string }>({
  items,
  className,
  disabled,
  onReorder,
  render,
}: {
  items: T[]
  className: string
  disabled: boolean
  onReorder: (names: string[]) => void
  render: (item: T) => ReactNode
}) {
  return (
    <PointerSortable
      items={items}
      getKey={(item) => item.name}
      label={(item) => item.name}
      className={className}
      disabled={disabled}
      onReorder={onReorder}
      render={(item) => render(item)}
    />
  )
}
