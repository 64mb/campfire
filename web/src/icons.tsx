const paths = {
  flame: "M12 22c4 0 7-3 7-7 0-3.5-2-6-4-7.5.2 2-1 3-2 3.5C13 7 11 4 9 2c0 3-1 5-2 7-1.5 2-2 4-2 6 0 4 3 7 7 7Z M9 19c0-2 1.5-3.5 3-5 1.5 1.5 3 3 3 5a3 3 0 0 1-6 0Z",
  settings: "M10 3h4l.6 2.4 2 .9 2.2-1.2 2.2 3.8-1.9 1.5v2.3l1.9 1.5-2.2 3.8-2.2-1.2-2 .9L14 20h-4l-.6-2.3-2-.9-2.2 1.2L3 14.2l1.9-1.5v-2.3L3 8.9l2.2-3.8 2.2 1.2 2-.9L10 3Z M15 11.5a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
  close: "m6 6 12 12M18 6 6 18",
  plus: "M12 5v14M5 12h14",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  menu: "M4 6h16M4 12h16M4 18h16",
  search: "M21 21l-4.3-4.3M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z",
  hash: "M5 9h15M4 15h15M11 4 7 20m10-16-4 16",
  lock: "M7 11V8a5 5 0 0 1 10 0v3M5 11h14v10H5z",
  message: "M21 11a8 8 0 0 1-8 8H5l1-4a8 8 0 1 1 15-4Z",
  paperclip: "m21 11-8.5 8.5a5 5 0 0 1-7-7l9-9a3 3 0 0 1 4.2 4.2l-9 9a1 1 0 0 1-1.4-1.4l8.4-8.4",
  send: "M12 19V5m-6 6 6-6 6 6",
  login: "M14 4h6v16h-6M3 12h12m-4-4 4 4-4 4",
  logout: "M10 4H4v16h6m2-8h9m-4-4 4 4-4 4",
  save: "M4 4h13l3 3v13H4zM8 4v6h8V4M8 20v-6h8v6",
  check: "m5 12 4 4L19 6",
  user: "M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2M16 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z",
  globe: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20m-10-10a15 15 0 0 1 0 20 15 15 0 0 1 0-20Z",
  bell: "M6 9a6 6 0 0 1 12 0c0 6 3 7 3 7H3s3-1 3-7Zm4 11a2 2 0 0 0 4 0",
  image: "M3 3h18v18H3zM3 17l5-5 4 4 3-3 6 6M16 8h.01",
  copy: "M8 8h12v12H8zM16 8V4H4v12h4",
  trash: "M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5",
  edit: "m14 6 4 4M4 20l5-1L20 8l-4-4L5 15z",
  refresh: "M20 8a8 8 0 0 0-14-2L3 9m0-5v5h5m-4 7a8 8 0 0 0 14 2l3-3m0 5v-5h-5",
  link: "m10 13 4-4m-6 7-2 2a3 3 0 0 1-4-4l5-5a3 3 0 0 1 4 0m2 6a3 3 0 0 0 4 0l5-5a3 3 0 0 0-4-4l-2 2",
  mic: "M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0Zm-3 6a6 6 0 0 0 12 0m-6 6v4m-3 0h6",
  micOff: "m3 3 18 18M9 9v2a3 3 0 0 0 4 3m2-5V5a3 3 0 0 0-5-2m-4 8a6 6 0 0 0 10 4m2-4v1m-6 5v4m-3 0h6",
  phoneOff: "M3 15v-3a15 15 0 0 1 18 0v3h-5v-3a12 12 0 0 0-8 0v3H3z",
  headphones: "M3 14v-2a9 9 0 0 1 18 0v2M3 14h4v6H3zm14 0h4v6h-4z",
  volume: "M3 9h4l5-4v14l-5-4H3zm13 0a5 5 0 0 1 0 6m3-8a8 8 0 0 1 0 10",
  text: "M4 5h16M12 5v14m-4 0h8M4 5v3m16-3v3",
  eye: "M2 12s4-6 10-6 10 6 10 6-4 6-10 6-10-6-10-6Zm13 0a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
  eyeOff: "m3 3 18 18M10 6l2-.2c6 0 10 6.2 10 6.2s-1 2-3 3M6 7c-2 2-4 5-4 5s4 6 10 6c1 0 2 0 3-.5",
  bot: "M5 7h14v12H5zM12 3v4M2 11v4m20-4v4M9 12h.01M15 12h.01",
  shield: "M12 22s7-3 7-10V5l-7-3-7 3v7c0 7 7 10 7 10Z",
  file: "M5 3h9l5 5v13H5zM14 3v6h5M8 13h8m-8 4h8",
  qrCode: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zm11 0h3v3h-3zm7 0v7h-7",
  ban: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM5 5l14 14",
  volumeOff: "M3 9h4l5-4v14l-5-4H3zm13 0 6 6m0-6-6 6",
  download: "M12 3v12m-4-4 4 4 4-4M4 16v5h16v-5",
} as const;

export function Icon(props: { name: keyof typeof paths }) {
  return <svg class="ui-icon size-[20px]" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    stroke-width={props.name === "more" ? 3 : 1.75} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d={paths[props.name]} />
  </svg>;
}
