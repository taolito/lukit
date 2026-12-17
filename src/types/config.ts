export type ThemeMode = "system" | "light" | "dark";
export type ColorScheme = "indigo" | "teal" | "sage" | "rose" | "amber";

export interface WindowConfig {
  width: number;
  height: number;
  hideOnBlur: boolean;
}

export interface LukitConfig {
  shortcut: string;
  theme: ThemeMode;
  colorScheme: ColorScheme;
  window: WindowConfig;
}

export interface ColorSchemeOption {
  id: ColorScheme;
  name: string;
  desc: string;
  swatchLight: string;
  swatchDark: string;
  containerPreview: string;
}

export const COLOR_SCHEMES: ColorSchemeOption[] = [
  {
    id: "indigo",
    name: "靛蓝经典",
    desc: "Material Baseline",
    swatchLight: "#3F5AA9",
    swatchDark: "#B4C5FF",
    containerPreview: "#DBE1FF",
  },
  {
    id: "teal",
    name: "青碧海洋",
    desc: "Oceanic Teal",
    swatchLight: "#006A6A",
    swatchDark: "#80D5D4",
    containerPreview: "#9CF1F0",
  },
  {
    id: "sage",
    name: "森绿自然",
    desc: "Forest Sage",
    swatchLight: "#386A20",
    swatchDark: "#9CD67D",
    containerPreview: "#B8F397",
  },
  {
    id: "rose",
    name: "绯红樱花",
    desc: "Blossom Rose",
    swatchLight: "#984061",
    swatchDark: "#FFB0C8",
    containerPreview: "#FFD9E2",
  },
  {
    id: "amber",
    name: "琥珀暖陶",
    desc: "Warm Terracotta",
    swatchLight: "#855318",
    swatchDark: "#FCB975",
    containerPreview: "#FFDCBC",
  },
];
