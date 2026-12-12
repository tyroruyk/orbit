import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Check, ChevronDown } from "lucide-react";

export type CustomSelectOption = {
  value: string;
  label: string;
  group?: string;
};

type CustomSelectProps = {
  value: string;
  options: CustomSelectOption[];
  onChange: (value: string) => void;
  ariaLabel: string;
  placeholder?: string;
  emptyLabel?: string;
  disabled?: boolean;
  icon?: ReactNode;
  title?: string;
  className?: string;
  buttonClassName?: string;
  menuClassName?: string;
};

export default function CustomSelect({
  value,
  options,
  onChange,
  ariaLabel,
  placeholder = "Select...",
  emptyLabel = "No options available",
  disabled = false,
  icon,
  title,
  className = "",
  buttonClassName = "",
  menuClassName = "",
}: CustomSelectProps) {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(event.target as Node)
      ) {
        setOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [open]);

  const activeOption = options.find((opt) => opt.value === value);
  const displayLabel = activeOption?.label ?? placeholder;

  const groupedSections = useMemo(() => {
    const hasGroups = options.some((o) => Boolean(o.group));
    if (!hasGroups) {
      return [{ group: null as string | null, items: options }];
    }
    const map = new Map<string, CustomSelectOption[]>();
    for (const opt of options) {
      const key = opt.group ?? "Other";
      const bucket = map.get(key);
      if (bucket) bucket.push(opt);
      else map.set(key, [opt]);
    }
    return Array.from(map.entries()).map(([group, items]) => ({
      group,
      items,
    }));
  }, [options]);

  return (
    <div
      className={`agent-model-picker ${className}`.trim()}
      ref={containerRef}
    >
      <button
        type="button"
        className={`agent-model-button ${buttonClassName}`.trim()}
        disabled={disabled}
        onClick={() => setOpen((current) => !current)}
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-haspopup="listbox"
        title={title ?? displayLabel}
      >
        {icon}
        <span className="agent-model-name">{displayLabel}</span>
        <ChevronDown
          size={13}
          className={`agent-model-chevron ${open ? "is-open" : ""}`}
        />
      </button>

      {open && (
        <div
          className={`agent-model-menu ${menuClassName}`.trim()}
          role="listbox"
          aria-label={ariaLabel}
        >
          {options.length === 0 ? (
            <div className="agent-workspace-menu-empty">{emptyLabel}</div>
          ) : (
            <div className="agent-model-menu-list">
              {groupedSections.map((section, sIdx) => (
                <Fragment key={section.group ?? `ungrouped_${sIdx}`}>
                  {section.group && (
                    <div
                      className={`agent-model-group-header ${
                        sIdx > 0 ? "with-divider" : ""
                      }`}
                    >
                      {section.group}
                    </div>
                  )}
                  {section.items.map((opt) => {
                    const isSelected = opt.value === value;
                    return (
                      <button
                        key={opt.value}
                        type="button"
                        role="option"
                        aria-selected={isSelected}
                        className={`agent-model-option ${
                          isSelected ? "is-selected" : ""
                        }`}
                        onClick={() => {
                          onChange(opt.value);
                          setOpen(false);
                        }}
                        title={opt.label}
                      >
                        <span className="agent-model-option-label">
                          {opt.label}
                        </span>
                        {isSelected && <Check size={13} />}
                      </button>
                    );
                  })}
                </Fragment>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
