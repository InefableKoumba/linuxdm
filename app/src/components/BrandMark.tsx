interface BrandMarkProps {
  size?: number;
}

/**
 * Geometric split-segment download emblem for LinuxDM.
 * The three segmented bars above the arrow symbolize parallel dynamic segmentation.
 */
export function BrandMark({ size = 28 }: BrandMarkProps) {
  return (
    <svg
      className="brand-mark-svg"
      width={size}
      height={size}
      viewBox="0 0 28 28"
      fill="none"
      aria-hidden="true"
    >
      <rect width="28" height="28" rx="4" fill="var(--signal-primary)" />
      {/* Split-segment intake bars */}
      <rect x="6" y="5.5" width="4.5" height="2.2" rx="0.75" fill="#FFFFFF" opacity="0.92" />
      <rect x="11.75" y="5.5" width="4.5" height="2.2" rx="0.75" fill="#FFFFFF" opacity="0.72" />
      <rect x="17.5" y="5.5" width="4.5" height="2.2" rx="0.75" fill="#FFFFFF" opacity="0.92" />
      {/* Precision transfer shaft & chevron */}
      <path
        d="M14 9.75V18.25M14 18.25L9.75 14M14 18.25L18.25 14"
        stroke="#FFFFFF"
        strokeWidth="2.3"
        strokeLinecap="square"
        strokeLinejoin="miter"
      />
      {/* Base rail */}
      <rect x="6" y="21" width="16" height="2.2" rx="0.75" fill="#FFFFFF" />
    </svg>
  );
}
