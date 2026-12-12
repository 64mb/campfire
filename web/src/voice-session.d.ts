declare module "*overrides/voice_session.js" {
  export interface VoiceStatus {
    enabled: boolean;
    available: boolean;
    can_manage: boolean;
    participants: { slot: number; user_id: number; name: string }[];
  }

  export interface VoiceRoom {
    url: string;
    name: string;
    status?: VoiceStatus;
    managing?: AbortController | null;
  }

  export interface Call {
    room: VoiceRoom;
    phase: "joining" | "connected" | "reconnecting";
    muted: boolean;
    deafened: boolean;
    connection?: { playBlocked: boolean };
  }

  export class VoiceSession {
    constructor(options: { onChange: () => void; focusPanel: () => void });
    user?: string;
    room: VoiceRoom | null;
    call: Call | null;
    notice?: string;
    noticeRoom?: VoiceRoom | null;
    open: boolean;
    start(): void;
    stop(): void;
    setRoom(room: VoiceRoom | null): void;
    render(): void;
    toggleRoom(): Promise<void>;
    joinRoom(): Promise<void>;
    leaveCall(notice?: string, update?: boolean): void;
    toggleMute(): void;
    toggleDeafen(): void;
    playAll(): void;
  }
}
