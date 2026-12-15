import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement> & { size?: number };

function base({ size = 18, ...props }: IconProps) {
  return {
    width: size,
    height: size,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.8,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
    ...props
  };
}

export function PlusIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

export function TrashIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="M4 7h16M9 7V4.8c0-.4.4-.8.8-.8h4.4c.4 0 .8.4.8.8V7M6.5 7l.8 12.2c.1.5.5.8 1 .8h7.4c.5 0 .9-.3 1-.8L17.5 7M10 11v5M14 11v5" />
    </svg>
  );
}

export function SettingsIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="M12 15.2a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4Z" />
      <path d="M19.4 13.5c.1-.5.1-1 0-1.5l1.7-1.3-1.7-3-2 .8c-.4-.3-.9-.6-1.3-.8L15.8 5h-3.6l-.3 2.2c-.5.2-.9.5-1.3.8l-2-.8-1.7 3L8.6 12c-.1.5-.1 1 0 1.5l-1.7 1.3 1.7 3 2-.8c.4.3.9.6 1.3.8l.3 2.2h3.6l.3-2.2c.5-.2.9-.5 1.3-.8l2 .8 1.7-3-1.7-1.3Z" />
    </svg>
  );
}

export function SendIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="M4.5 12 20 4.5l-4.2 15.5-4.1-6.2L4.5 12Z" />
      <path d="m11.7 13.8 4.2-4.2" />
    </svg>
  );
}

export function StopIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <rect x="6.5" y="6.5" width="11" height="11" rx="2" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function RefreshIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="M20 11a8 8 0 1 0-2.3 5.7M20 5v6h-6" />
    </svg>
  );
}

export function KeyIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <circle cx="8" cy="15" r="3.5" />
      <path d="m10.8 12.2 8.2-8.2M16 7l3 3M13 10l2 2" />
    </svg>
  );
}

export function CloseIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="m6 6 12 12M18 6 6 18" />
    </svg>
  );
}

export function CopyIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <rect x="8" y="8" width="11" height="11" rx="2" />
      <path d="M16 8V6.8c0-.9-.7-1.8-1.8-1.8H6.8C5.7 5 5 5.9 5 6.8v7.4c0 1.1.9 1.8 1.8 1.8H8" />
    </svg>
  );
}

export function CheckIcon(props: IconProps) {
  return (
    <svg {...base(props)}>
      <path d="m5 12.5 4.3 4.3L19 7" />
    </svg>
  );
}

export function LogoMark({ size = 34 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id="ogd-bg" x1="4" y1="2" x2="60" y2="62" gradientUnits="userSpaceOnUse">
          <stop stopColor="#0B1224" />
          <stop offset="1" stopColor="#0D4A43" />
        </linearGradient>
        <linearGradient id="ogd-mint" x1="16" y1="18" x2="48" y2="48" gradientUnits="userSpaceOnUse">
          <stop stopColor="#99F6E4" />
          <stop offset="1" stopColor="#5EEAD4" />
        </linearGradient>
      </defs>
      <rect width="64" height="64" rx="16" fill="url(#ogd-bg)" />
      <rect x="1" y="1" width="62" height="62" rx="15" stroke="white" strokeOpacity=".14" strokeWidth="1.5" />
      <rect x="14" y="15" width="36" height="28" rx="8.5" stroke="url(#ogd-mint)" strokeWidth="3" fill="white" fillOpacity=".04" />
      <path d="m23.5 23.5 7 6.5-7 6.5" stroke="#99F6E4" strokeWidth="3.4" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M35.5 36.5h6.5" stroke="#F0FDFA" strokeWidth="3.4" strokeLinecap="round" />
      <path d="M20.5 43 23.5 48.5 28.5 43.5" stroke="#5EEAD4" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="50" cy="14" r="4.5" fill="#FBBF24" stroke="#FFFBEB" strokeWidth="1.4" />
    </svg>
  );
}
