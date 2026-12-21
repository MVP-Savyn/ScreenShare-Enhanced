declare namespace JSX {
    interface IntrinsicElements {
        [elemName: string]: any;
    }
}

declare module "*.css" {}

declare module "@main/csp" {
    export const ConnectSrc: string[];
    export const ImageAndMediaSrc: string[];
    export const FrameSrc: string[];
    export const CspPolicies: Record<string, string[]>;
}

declare module "electron" {
    export interface IpcMainInvokeEvent {
        sender: unknown;
    }
    export const app: {
        once(event: string, listener: () => void): void;
        getPath(name: string): string;
    };
    export const desktopCapturer: {
        getSources(options: {
            types: Array<"screen" | "window">;
            thumbnailSize?: { width: number; height: number };
            fetchWindowIcons?: boolean;
        }): Promise<Array<{
            id: string;
            name: string;
            thumbnail: { isEmpty?(): boolean; toDataURL(): string };
            appIcon?: { isEmpty?(): boolean; toDataURL(): string } | null;
            display_id?: string;
        }>>;
    };
    export const ipcMain: {
        on(channel: string, listener: (event: any, ...args: any[]) => void): void;
        removeAllListeners(channel: string): void;
    };
    export const shell: {
        openExternal(url: string): Promise<void>;
        openPath(path: string): Promise<string>;
    };
    export const systemPreferences: {
        getMediaAccessStatus?(mediaType: "microphone" | "camera" | "screen"): "not-determined" | "granted" | "denied" | "restricted" | "unknown";
    };
    export class BrowserWindow {
        constructor(options?: any);
        webContents: {
            executeJavaScript(code: string): Promise<any>;
            getURL(): string;
            on(event: string, listener: (...args: any[]) => void): void;
            setWindowOpenHandler(handler: (details: { url: string }) => { action: "allow" | "deny" }): void;
        };
        loadURL(url: string): Promise<void>;
        show(): void;
        hide(): void;
        focus(): void;
        close(): void;
        destroy(): void;
        isDestroyed(): boolean;
        on(event: string, listener: (...args: any[]) => void): void;
        static getFocusedWindow(): BrowserWindow | null;
        static getAllWindows(): BrowserWindow[];
    }
}

declare module "@api/ChatButtons" {
    export type ChatBarButtonFactory = (props: { isMainChat: boolean; channel: { id: string } }) => any;
    export const ChatBarButton: any;
}

declare module "@api/Settings" {
    export function definePluginSettings<T extends Record<string, any>>(def: T): {
        store: { [K in keyof T]: any };
        def: T;
        pluginName?: string;
    };
}

declare module "@utils/discord" {
    export function getCurrentChannel(): { id: string; name?: string } | null;
    export function sendMessage(channelId: string, payload: { content: string }): Promise<void>;
    export function copyWithToast(text: string, message?: string): void;
}

declare module "@utils/types" {
    export type IconComponent = (props: { height?: number; width?: number; className?: string }) => any;
    export const OptionType: {
        STRING: number;
        NUMBER: number;
        BOOLEAN: number;
        SELECT: number;
    };
    export default function definePlugin<T>(def: T): T;
}

declare module "@webpack/common" {
    export const React: any;
    export const ReactDOM: any;
    export const UserStore: { getCurrentUser(): { id?: string; username?: string; globalName?: string } | null };
    export const openModal: (render: (props: { onClose: () => void }) => any) => string;
    export const showToast: (message: string, type?: number) => void;
    export const useEffect: (fn: () => void | (() => void), deps?: any[]) => void;
    export const useMemo: <T>(fn: () => T, deps?: any[]) => T;
    export const useRef: <T>(initial: T) => { current: T };
    export const useState: <T>(initial: T | (() => T)) => [T, (v: T | ((prev: T) => T)) => void];
}

interface Window {
    VencordNative?: {
        pluginHelpers?: {
            ScreenShareEnhanced?: Record<string, (...args: any[]) => Promise<any>>;
            CinemaCord?: Record<string, (...args: any[]) => Promise<any>>;
        };
    };
    Vencord?: any;
}
