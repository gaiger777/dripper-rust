import { useRef } from "react";

interface Props {
  orientation: "horizontal" | "vertical";
  onDrag: (delta: number) => void;
  onDragStart?: () => void;
}

export function Resizer({ orientation, onDrag, onDragStart }: Props) {
  const last = useRef(0);

  const handleMouseDown = (e: React.MouseEvent) => {
    e.preventDefault();
    onDragStart?.();
    last.current = orientation === "horizontal" ? e.clientY : e.clientX;
    document.body.style.cursor =
      orientation === "horizontal" ? "row-resize" : "col-resize";
    document.body.style.userSelect = "none";

    const onMove = (ev: MouseEvent) => {
      const cur = orientation === "horizontal" ? ev.clientY : ev.clientX;
      const delta = cur - last.current;
      last.current = cur;
      if (delta !== 0) onDrag(delta);
    };

    const onUp = () => {
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
    };

    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  };

  return (
    <div
      className={
        "resizer " + (orientation === "horizontal" ? "horizontal" : "vertical")
      }
      onMouseDown={handleMouseDown}
    />
  );
}
