export type IconName =
  | "folder"
  | "plus"
  | "copy"
  | "check"
  | "trash"
  | "search"
  | "settings"
  | "undo"
  | "redo"
  | "code"
  | "edit"
  | "external"
  | "more"
  | "outline"
  | "link"
  | "globe"
  | "chevron"
  | "terminal"
  | "rocket"
  | "file"
  | "pin"
  | "grid"
  | "list"
  | "sidebar";

const paths: Record<IconName, string> = {
  folder: "M3 7V5a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z",
  plus: "M12 5v14M5 12h14",
  copy: "M8 8h12v12H8zM16 4H4v12",
  check: "m4.5 12.5 5 5 10-11",
  trash: "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7",
  search: "M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z",
  settings: "M4 7h16M4 17h16M8 4v6M16 14v6",
  undo: "M8 4 3 9l5 5M3 9h10a7 7 0 0 1 7 7v4",
  redo: "m16 4 5 5-5 5M21 9H11a7 7 0 0 0-7 7v4",
  code: "m8 5-6 7 6 7m8-14 6 7-6 7M14 3l-4 18",
  edit: "m4 16 12-12 4 4L8 20H4v-4ZM14 6l4 4",
  external: "M14 3h7v7M21 3l-11 11M10 3H4v18h17v-6",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  outline: "M4 6h16M8 12h12M8 18h12M4 12h.01M4 18h.01",
  link: "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
  globe: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20ZM2 12h20M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10Z",
  chevron: "m9 6 6 6-6 6",
  terminal: "m4 17 6-6-6-6M12 19h8",
  rocket: "M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09ZM12 15l-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2Z",
  file: "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M8 13h8M8 17h6",
  pin: "M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 1 1 0 0 0 1-1V4a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v1a1 1 0 0 0 1 1 1 1 0 0 1 1 1v3.76Z",
  grid: "M3 3h7v7H3zM14 3h7v7h-7zM14 14h7v7h-7zM3 14h7v7H3z",
  list: "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01",
  sidebar: "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5Zm6-2v18",
};

export default function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={name === "more" ? "2.65" : "1.65"}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={paths[name]} />
    </svg>
  );
}
