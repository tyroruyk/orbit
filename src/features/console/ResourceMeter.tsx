import { memo } from "react";
import { Activity, AlertTriangle, Clock, Wrench } from "lucide-react";
import type { MeterSnapshot } from "../../lib/types";

type ResourceMeterProps = {
  meter: MeterSnapshot | null;
  isStreaming: boolean;
};

function formatElapsed(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const mins = Math.floor(secs / 60);
  const rem = Math.round(secs % 60);
  return `${mins}m ${rem}s`;
}

function formatTokens(tokens: number): string {
  if (tokens >= 1000) return `${(tokens / 1000).toFixed(1)}k`;
  return `${tokens}`;
}

const ResourceMeter = memo(function ResourceMeter({
  meter,
  isStreaming,
}: ResourceMeterProps) {
  if (!meter) return null;

  const pct = Math.min(100, Math.max(0, Math.round(meter.contextPercent)));

  return (
    <div
      className={`resource-meter ${meter.lowBudget ? "resource-meter-warn" : ""}`}
      role="status"
      aria-live="polite"
    >
      <div className="meter-item">
        <Activity size={12} className={isStreaming ? "pulse" : ""} />
        <span>
          Round {meter.round}/{meter.maxRounds}
        </span>
      </div>

      <div className="meter-item meter-context">
        {meter.contextLimit > 0 ? (
          <>
            <span>Context {pct}%</span>
            <div className="meter-bar">
              <div
                className="meter-bar-fill"
                style={{ width: `${pct}%` }}
                data-warn={pct >= 75}
              />
            </div>
          </>
        ) : (
          <span>~{formatTokens(meter.estimatedTokens)} tok</span>
        )}
      </div>

      <div className="meter-item">
        <Wrench size={12} />
        <span>{meter.toolCalls} tools</span>
      </div>

      <div className="meter-item">
        <Clock size={12} />
        <span>{formatElapsed(meter.elapsedMs)}</span>
      </div>

      {meter.lowBudget && (
        <div className="meter-item meter-warning-tag">
          <AlertTriangle size={12} />
          <span>Low budget</span>
        </div>
      )}
    </div>
  );
});

export default ResourceMeter;
