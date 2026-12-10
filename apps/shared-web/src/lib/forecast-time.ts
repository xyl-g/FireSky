type Row = Record<string, unknown>;

/** Canonical UTC identity without discarding fractional seconds from Rust timestamps. */
export function utcTime(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const match = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,9}))?(Z|[+-]\d{2}:\d{2})$/i.exec(value);
  if (!match) return null;
  const dateTime = match[1].toUpperCase();
  const zone = match[3].toUpperCase();
  const wall = Date.parse(`${dateTime}Z`);
  if (!Number.isFinite(wall) || new Date(wall).toISOString().slice(0, 19) !== dateTime) return null;
  const time = Date.parse(`${dateTime}${zone}`);
  if (!Number.isFinite(time)) return null;
  const fraction = (match[2] ?? "").replace(/0+$/, "");
  return new Date(time).toISOString().replace(".000Z", `${fraction ? `.${fraction}` : ""}Z`);
}

/** Shift an offset-aware timestamp without losing sub-millisecond digits. */
export function offsetUtcTime(value: unknown, offsetMinutes: number): string | null {
  const utc = utcTime(value);
  if (!utc || !Number.isInteger(offsetMinutes) || Math.abs(offsetMinutes) > 1440) return null;
  const match = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?Z$/.exec(utc);
  if (!match) return null;
  const epoch = Date.parse(`${match[1]}Z`);
  if (!Number.isFinite(epoch)) return null;
  const shifted = new Date(epoch + offsetMinutes * 60_000).toISOString().slice(0, 19);
  if (!/^\d{4}-/.test(shifted)) return null;
  return `${shifted}${match[2] ? `.${match[2]}` : ""}Z`;
}

export function stepUtc(step: Row): string | null {
  return utcTime(step.valid_time_utc) ?? utcTime(step.valid_time_local);
}

export function forecastTimes(report: Row | null): Array<{ utc: string; step: Row }> {
  const seen = new Set<string>();
  return (Array.isArray(report?.steps) ? report.steps : []).flatMap((value) => {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return [];
    const step = value as Row;
    const utc = stepUtc(step);
    if (!utc || seen.has(utc)) return [];
    seen.add(utc);
    return [{ utc, step }];
  });
}

export function defaultForecastTime(report: Row | null): string | null {
  const times = forecastTimes(report);
  const best = utcTime(report?.best_time_utc) ?? utcTime(report?.best_time_local);
  if (best && times.some((row) => row.utc === best)) return best;
  const peak = times.filter(({ step }) => step.valid !== false && typeof step.instant_quality_index === "number"
    && Number.isFinite(step.instant_quality_index)).reduce<typeof times[number] | null>((best, row) =>
      !best || (row.step.instant_quality_index as number) > (best.step.instant_quality_index as number) ? row : best, null);
  return peak?.utc ?? times[0]?.utc ?? null;
}

/** Report-local window dates must never be interpreted in the browser's timezone. */
export function skyTimeline(report: Row | null, timezone: string, now = Date.now()) {
  const window = report?.timing_window as Row | undefined;
  if (!window || typeof window !== "object") return null;
  const local = (value: unknown) => {
    if (typeof value !== "string") return null;
    const match = /^(?:(\d{4}-\d{2}-\d{2})[T ])?(\d{2}):(\d{2})(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})?$/.exec(value);
    if (!match || +match[2] > 23 || +match[3] > 59) return null;
    return { date: match[1], label: `${match[2]}:${match[3]}`, minutes: +match[2] * 60 + +match[3] };
  };
  const start = local(window.start_time_local), end = local(window.end_time_local), best = local(report?.best_time_local);
  if (!start || !end) return null;
  const targetDate = start.date ?? (typeof report?.target_date === "string" ? report.target_date : "");
  const day = /^\d{4}-\d{2}-\d{2}$/.test(targetDate) ? Date.parse(`${targetDate}T00:00:00Z`) : NaN;
  const wallTime = (point: NonNullable<ReturnType<typeof local>>) => {
    const date = point.date ? Date.parse(`${point.date}T00:00:00Z`) : day + (point.minutes < start.minutes ? 86_400_000 : 0);
    return date + point.minutes * 60_000;
  };
  const offsetTime = (value: unknown) => typeof value === "string" && /(?:Z|[+-]\d{2}:\d{2})$/.test(value) ? Date.parse(value) : NaN;
  const absoluteStart = offsetTime(window.start_time_local), absoluteEnd = offsetTime(window.end_time_local), absoluteBest = offsetTime(report?.best_time_local);
  const absolute = Number.isFinite(absoluteStart) && Number.isFinite(absoluteEnd) && (!best || Number.isFinite(absoluteBest));
  const startTime = absolute ? absoluteStart : day + start.minutes * 60_000;
  const endTime = absolute ? absoluteEnd : wallTime(end);
  const bestTime = absolute ? absoluteBest : best ? wallTime(best) : NaN;
  const span = Number.isFinite(endTime - startTime) && endTime > startTime
    ? (endTime - startTime) / 60_000 : (end.minutes - start.minutes + 1440) % 1440 || 1440;
  const bestRelative = best ? (Number.isFinite(bestTime - startTime) ? (bestTime - startTime) / 60_000
    : (best.minutes - start.minutes + 1440) % 1440) : null;
  let nowLocal = NaN;
  try {
    const parts = new Intl.DateTimeFormat("en-GB", { timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" }).formatToParts(now);
    const part = (type: string) => parts.find((p) => p.type === type)?.value;
    nowLocal = Date.parse(`${part("year")}-${part("month")}-${part("day")}T${part("hour")}:${part("minute")}:${part("second")}Z`);
  } catch { /* Invalid timezones leave the static report window readable. */ }
  const current = absolute ? now : nowLocal;
  const inWindow = current >= startTime && current <= endTime;
  const remaining = inWindow && bestTime > current ? Math.max(0, Math.floor((bestTime - current) / 60_000)) : null;
  const countdown = remaining === null ? null : remaining >= 60 ? `${Math.floor(remaining / 60)} 小时 ${remaining % 60} 分后` : `${remaining} 分钟后`;
  return { startLabel: start.label, endLabel: end.label, bestLabel: best?.label ?? null,
    bestPct: bestRelative === null ? null : Math.max(0, Math.min(100, bestRelative / span * 100)), countdown };
}
