export function BrandShieldLogo({ size = 24 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
      style={{ flexShrink: 0 }}
    >
      <path
        d="M16 2.5L4.5 7V15.4C4.5 22.4 9.4 28.4 16 30C22.6 28.4 27.5 22.4 27.5 15.4V7L16 2.5Z"
        fill="var(--accent-primary)"
        stroke="var(--accent-evidence)"
        strokeWidth="1.5"
      />
      <circle cx="16" cy="14" r="4" stroke="#FFFFFF" strokeWidth="1.6" />
      <path d="M16 7.5V10M16 18V22.5M9.5 14H12M20 14H22.5" stroke="#FFFFFF" strokeWidth="1.5" />
      <circle cx="16" cy="14" r="1.4" fill="var(--accent-evidence)" />
    </svg>
  );
}
