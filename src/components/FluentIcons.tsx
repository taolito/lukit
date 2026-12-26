import React, { useId } from "react";

export type FluentIconKind =
  | "settings"
  | "store"
  | "activity"
  | "json"
  | "calculator"
  | "plugin"
  | "refresh"
  | "app";

interface FluentIconProps {
  kind: FluentIconKind;
  size?: number;
  className?: string;
}

/**
 * Fluent 2 风格多层渐变矢量图标（无方形纯色底盒，自带轻盈立体投影）
 */
export const FluentIcon: React.FC<FluentIconProps> = ({
  kind,
  size = 32,
  className = "",
}) => {
  const uid = useId().replace(/:/g, "");

  if (kind === "settings") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`set-outer-${uid}`} x1="4" y1="3" x2="28" y2="29" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#9ED8FF" />
            <stop offset="50%" stopColor="#5DA9EC" />
            <stop offset="100%" stopColor="#2B6CB8" />
          </linearGradient>
          <linearGradient id={`set-inner-${uid}`} x1="10" y1="10" x2="22" y2="22" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#E6F5FF" />
            <stop offset="100%" stopColor="#9ACDF9" />
          </linearGradient>
        </defs>
        <path
          d="M13.56 3.52C14.12 2.58 15.88 2.58 16.44 3.52L17.6 5.48C18.02 6.18 18.88 6.5 19.65 6.23L21.82 5.47C22.85 5.11 23.95 5.99 23.75 7.06L23.34 9.31C23.19 10.12 23.62 10.92 24.37 11.27L26.44 12.24C27.43 12.71 27.67 14.07 26.92 14.87L25.37 16.53C24.81 17.13 24.72 18.04 25.15 18.74L26.35 20.68C26.93 21.62 26.25 22.84 25.15 22.92L22.87 23.09C22.05 23.15 21.37 23.76 21.22 24.57L20.81 26.82C20.61 27.9 19.31 28.43 18.38 27.85L16.44 26.64C15.74 26.21 14.84 26.27 14.21 26.8L12.46 28.26C11.62 28.96 10.33 28.53 10.09 27.47L9.58 25.24C9.4 24.44 8.69 23.87 7.87 23.85L5.58 23.78C4.48 23.75 3.74 22.56 4.28 21.61L5.39 19.62C5.79 18.9 5.66 18.01 5.07 17.43L3.45 15.84C2.67 15.07 2.86 13.7 3.83 13.2L5.86 12.14C6.59 11.76 6.98 10.94 6.8 10.13L6.3 7.9C6.06 6.83 7.12 5.91 8.17 6.23L10.36 6.9C11.14 7.14 11.99 6.79 12.39 6.07L13.56 3.52Z"
          fill={`url(#set-outer-${uid})`}
        />
        <circle cx="15.4" cy="15.8" r="5.6" fill={`url(#set-inner-${uid})`} />
        <circle cx="15.4" cy="15.8" r="2.8" fill="#21518F" fillOpacity="0.88" />
      </svg>
    );
  }

  if (kind === "store") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`st-bag-${uid}`} x1="5" y1="7" x2="27" y2="29" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#72D1FF" />
            <stop offset="55%" stopColor="#3B8EEA" />
            <stop offset="100%" stopColor="#255CC9" />
          </linearGradient>
          <linearGradient id={`st-handle-${uid}`} x1="11" y1="3" x2="21" y2="11" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#B8E7FF" />
            <stop offset="100%" stopColor="#5AA9F4" />
          </linearGradient>
        </defs>
        <path
          d="M11 10.5V8.4C11 5.64 13.24 3.4 16 3.4C18.76 3.4 21 5.64 21 8.4V10.5"
          stroke={`url(#st-handle-${uid})`}
          strokeWidth="2.6"
          strokeLinecap="round"
        />
        <rect x="4.5" y="9.5" width="23" height="18.5" rx="5.5" fill={`url(#st-bag-${uid})`} />
        <rect x="10.2" y="14.2" width="4.8" height="4.8" rx="1.2" fill="#FFFFFF" fillOpacity="0.92" />
        <rect x="17" y="14.2" width="4.8" height="4.8" rx="1.2" fill="#FFFFFF" fillOpacity="0.72" />
        <rect x="10.2" y="20.6" width="4.8" height="4.8" rx="1.2" fill="#FFFFFF" fillOpacity="0.72" />
        <rect x="17" y="20.6" width="4.8" height="4.8" rx="1.2" fill="#C7EDFF" fillOpacity="0.95" />
      </svg>
    );
  }

  if (kind === "json") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`js-left-${uid}`} x1="4" y1="5" x2="16" y2="27" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#7DE2FC" />
            <stop offset="100%" stopColor="#3B82F6" />
          </linearGradient>
          <linearGradient id={`js-right-${uid}`} x1="16" y1="5" x2="28" y2="27" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#A78BFA" />
            <stop offset="100%" stopColor="#6366F1" />
          </linearGradient>
          <linearGradient id={`js-dot-${uid}`} x1="12" y1="12" x2="20" y2="20" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#FDE68A" />
            <stop offset="100%" stopColor="#F59E0B" />
          </linearGradient>
        </defs>
        <path
          d="M12.2 6.2C9.6 6.2 8.5 7.5 8.5 9.8V12.5C8.5 14.1 7.6 15.2 6 16C7.6 16.8 8.5 17.9 8.5 19.5V22.2C8.5 24.5 9.6 25.8 12.2 25.8"
          stroke={`url(#js-left-${uid})`}
          strokeWidth="3.1"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M19.8 6.2C22.4 6.2 23.5 7.5 23.5 9.8V12.5C23.5 14.1 24.4 15.2 26 16C24.4 16.8 23.5 17.9 23.5 19.5V22.2C23.5 24.5 22.4 25.8 19.8 25.8"
          stroke={`url(#js-right-${uid})`}
          strokeWidth="3.1"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <circle cx="16" cy="12.5" r="2.1" fill={`url(#js-dot-${uid})`} />
        <circle cx="16" cy="19.5" r="2.1" fill={`url(#js-dot-${uid})`} />
      </svg>
    );
  }

  if (kind === "calculator") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`ca-body-${uid}`} x1="6" y1="3" x2="26" y2="29" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#72D8FF" />
            <stop offset="55%" stopColor="#3B82F6" />
            <stop offset="100%" stopColor="#1D4ED8" />
          </linearGradient>
          <linearGradient id={`ca-eq-${uid}`} x1="18" y1="18" x2="24" y2="26" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#FDE68A" />
            <stop offset="100%" stopColor="#F59E0B" />
          </linearGradient>
        </defs>
        <rect x="6" y="3.5" width="20" height="25" rx="5" fill={`url(#ca-body-${uid})`} />
        <rect x="9" y="6.8" width="14" height="5.2" rx="1.8" fill="#E0F2FE" fillOpacity="0.92" />
        <circle cx="11" cy="16" r="1.7" fill="#FFFFFF" fillOpacity="0.9" />
        <circle cx="16" cy="16" r="1.7" fill="#FFFFFF" fillOpacity="0.9" />
        <circle cx="11" cy="21" r="1.7" fill="#FFFFFF" fillOpacity="0.9" />
        <circle cx="16" cy="21" r="1.7" fill="#FFFFFF" fillOpacity="0.9" />
        <rect x="19.2" y="14.3" width="3.8" height="8.5" rx="1.6" fill={`url(#ca-eq-${uid})`} />
      </svg>
    );
  }

  if (kind === "refresh") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`rf-a-${uid}`} x1="5" y1="5" x2="27" y2="27" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#6EE7B7" />
            <stop offset="55%" stopColor="#22C55E" />
            <stop offset="100%" stopColor="#0EA5E9" />
          </linearGradient>
        </defs>
        <path
          d="M25.5 15.5C25.5 20.75 21.25 25 16 25C11.95 25 8.5 22.47 7.12 18.9"
          stroke={`url(#rf-a-${uid})`}
          strokeWidth="3"
          strokeLinecap="round"
        />
        <path
          d="M6.5 16.5C6.5 11.25 10.75 7 16 7C20.05 7 23.5 9.53 24.88 13.1"
          stroke={`url(#rf-a-${uid})`}
          strokeWidth="3"
          strokeLinecap="round"
        />
        <path
          d="M21.2 13.2H25.8V8.6"
          stroke="#6EE7B7"
          strokeWidth="2.8"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M10.8 18.8H6.2V23.4"
          stroke="#38BDF8"
          strokeWidth="2.8"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }

  if (kind === "plugin") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`pl-a-${uid}`} x1="5" y1="4" x2="27" y2="28" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#C084FC" />
            <stop offset="55%" stopColor="#818CF8" />
            <stop offset="100%" stopColor="#38BDF8" />
          </linearGradient>
        </defs>
        <path
          d="M14.2 5.2C14.2 3.87 15.27 2.8 16.6 2.8C17.93 2.8 19 3.87 19 5.2V7H22.6C24.04 7 25.2 8.16 25.2 9.6V13.2H27C28.33 13.2 29.4 14.27 29.4 15.6C29.4 16.93 28.33 18 27 18H25.2V22.6C25.2 24.04 24.04 25.2 22.6 25.2H18.4V23.8C18.4 22.58 17.42 21.6 16.2 21.6C14.98 21.6 14 22.58 14 23.8V25.2H9.4C7.96 25.2 6.8 24.04 6.8 22.6V18.2H8.2C9.42 18.2 10.4 17.22 10.4 16C10.4 14.78 9.42 13.8 8.2 13.8H6.8V9.6C6.8 8.16 7.96 7 9.4 7H14.2V5.2Z"
          fill={`url(#pl-a-${uid})`}
        />
      </svg>
    );
  }

  if (kind === "activity") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        fill="none"
        className={`fluent-svg-icon ${className}`}
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={`act-bg-${uid}`} x1="4" y1="4" x2="28" y2="28" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#4CE0B3" />
            <stop offset="55%" stopColor="#17B890" />
            <stop offset="100%" stopColor="#0E7C6B" />
          </linearGradient>
        </defs>
        <rect x="4" y="5" width="24" height="22" rx="6" fill={`url(#act-bg-${uid})`} />
        <rect x="4" y="5" width="24" height="7" rx="3.5" fill="#FFFFFF" fillOpacity="0.18" />
        <path
          d="M7.5 17.5H11.2L13.6 11.5L17.4 21.5L20.1 15.2L21.7 17.5H24.5"
          stroke="#FFFFFF"
          strokeWidth="2.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      className={`fluent-svg-icon ${className}`}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`ap-bg-${uid}`} x1="5" y1="5" x2="27" y2="27" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#67C7FA" />
          <stop offset="100%" stopColor="#3B6EE8" />
        </linearGradient>
      </defs>
      <rect x="4.5" y="5.5" width="23" height="21" rx="5.5" fill={`url(#ap-bg-${uid})`} />
      <rect x="4.5" y="5.5" width="23" height="6" rx="3" fill="#FFFFFF" fillOpacity="0.22" />
      <circle cx="9.2" cy="8.5" r="1.2" fill="#FFFFFF" fillOpacity="0.85" />
      <circle cx="13" cy="8.5" r="1.2" fill="#FFFFFF" fillOpacity="0.6" />
      <rect x="9" y="15.5" width="14" height="2.4" rx="1.2" fill="#FFFFFF" fillOpacity="0.88" />
      <rect x="9" y="20" width="9" height="2.4" rx="1.2" fill="#FFFFFF" fillOpacity="0.62" />
    </svg>
  );
};

export function resolveFluentIconKind(
  itemId: string,
  iconKey: string,
  category: string
): FluentIconKind {
  if (itemId === "cmd:settings" || iconKey === "settings") return "settings";
  if (itemId === "cmd:plugin-store" || iconKey === "store") return "store";
  if (itemId === "cmd:task-manager" || iconKey === "activity") return "activity";
  if (itemId === "cmd:rescan-apps" || iconKey === "refresh") return "refresh";
  if (itemId.includes("calculator") || iconKey === "calculator") return "calculator";
  if (category === "plugin") return "plugin";
  return "app";
}
