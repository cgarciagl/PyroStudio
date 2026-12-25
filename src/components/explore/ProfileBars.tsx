/** Bars of a column of the data profile: small in the list, clickable in the detail. */

export interface ProfileBar {
  count: number;
  title: string;
  onClick?: () => void;
}

interface ProfileBarsProps {
  bars: ProfileBar[];
  active?: boolean;
  className?: string;
}

export function ProfileBars({ bars, active = false, className = "h-6 w-28" }: ProfileBarsProps) {
  const highest = Math.max(1, ...bars.map((bar) => bar.count));
  const fill = active ? "bg-accent" : "bg-fg-subtle";
  return (
    <div className={`flex items-end gap-px ${className}`}>
      {bars.map((bar, i) => {
        // A bin with few rows must still be seen.
        const style = { height: bar.count ? `max(${(bar.count / highest) * 100}%, 1px)` : "0" };
        return bar.onClick ? (
          <button
            key={i}
            type="button"
            onClick={bar.onClick}
            title={bar.title}
            aria-label={bar.title}
            disabled={bar.count === 0}
            className="group flex-1 min-w-0 h-full flex items-end"
          >
            <span className={`block w-full ${fill} group-hover:bg-accent`} style={style} />
          </button>
        ) : (
          <span key={i} aria-hidden="true" className={`flex-1 min-w-0 ${fill}`} style={style} />
        );
      })}
    </div>
  );
}
