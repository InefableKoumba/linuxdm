interface BrandMarkProps {
  size?: number;
}

/**
 * LinuxDM emblem: a download arrow split into three parallel lanes, like a file fetched over
 * several connections. Master copy: `brand/icon.svg`.
 */
export function BrandMark({ size = 28 }: BrandMarkProps) {
  return (
    <svg
      className="brand-mark-svg"
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
    >
      <rect width="32" height="32" rx="4.5" fill="var(--signal-primary)" />
      <path d="M4 12h8v12l-8-8zM14 4h4v22l-2 2-2-2zM20 12h8v4l-8 8z" fill="#FFFFFF" />
    </svg>
  );
}
