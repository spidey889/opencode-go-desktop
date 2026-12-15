import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  cancelChat,
  clearApiKey,
  fetchModels,
  fetchUsage,
  hasApiKey,
  isCancellation,
  isTauriRuntime,
  saveApiKey,
  streamChat,
  toApiError
} from "./lib/api";
import { ChatPane } from "./components/ChatPane";
import { Composer } from "./components/Composer";
import { SettingsIcon } from "./components/Icons";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar } from "./components/Sidebar";
import { DEFAULT_MODEL, FALLBACK_GO_MODELS, formatModelLabel, mergeModelOptions } from "./lib/models";
import { createId } from "./lib/session";
import { createConversation, loadState, saveState, titleFromText } from "./lib/storage";
import type {
  ChatMessage,
  Conversation,
  ModelInfo,
  NormalizedUsage,
  ProviderMessage,
  StoredState,
  StreamingState
} from "./lib/types";

function updateConversation(state: StoredState, id: string, updater: (conversation: Conversation) => Conversation): StoredState {
  return {
    ...state,
    conversations: state.conversations.map((conversation) => conversation.id === id ? updater(conversation) : conversation)
  };
}

function toProviderMessages(messages: ChatMessage[]): ProviderMessage[] {
  return messages
    .filter((message) => (message.role === "user" || message.role === "assistant") && !message.error && message.content.trim())
    .map((message) => ({ role: message.role, content: message.content }));
}

export default function App() {
  const [store, setStore] = useState<StoredState>(() => loadState());
  const [keySaved, setKeySaved] = useState<boolean | null>(null);
  const [rawModels, setRawModels] = useState<ModelInfo[]>(FALLBACK_GO_MODELS);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [modelsNote, setModelsNote] = useState<string | null>(null);
  const [usage, setUsage] = useState<NormalizedUsage | null>(null);
  const [usageLoading, setUsageLoading] = useState(false);
  const [usageError, setUsageError] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [streaming, setStreaming] = useState<StreamingState | null>(null);
  const [stopping, setStopping] = useState(false);
  const [input, setInput] = useState("");
  const [banner, setBanner] = useState<string | null>(null);
  const [tauriRuntime] = useState(isTauriRuntime);
  const cancelledRequestsRef = useRef<Set<string>>(new Set());

  const activeConversation = useMemo(
    () => store.conversations.find((conversation) => conversation.id === store.activeId) ?? store.conversations[0] ?? null,
    [store.activeId, store.conversations]
  );

  const selectedModel = activeConversation?.model || store.selectedModel || DEFAULT_MODEL;
  const { models: modelOptions } = useMemo(
    () => mergeModelOptions(rawModels, selectedModel),
    [rawModels, selectedModel]
  );

  useEffect(() => {
    saveState(store);
  }, [store]);

  useEffect(() => {
    if (!store.activeId || !store.conversations.some((conversation) => conversation.id === store.activeId)) {
      const fallbackId = store.conversations[0]?.id ?? null;
      if (fallbackId !== store.activeId) setStore((current) => ({ ...current, activeId: fallbackId }));
    }
  }, [store.activeId, store.conversations]);

  const refreshModels = useCallback(async () => {
    if (!isTauriRuntime()) return;
    setModelsLoading(true);
    try {
      const fetched = await fetchModels();
      if (fetched.length) {
        setRawModels(fetched);
        setModelsNote(null);
      } else {
        setRawModels(FALLBACK_GO_MODELS);
        setModelsNote("The Go models endpoint returned an empty list; showing built-in model names.");
      }
    } catch (error) {
      setRawModels(FALLBACK_GO_MODELS);
      setModelsNote(toApiError(error).message);
    } finally {
      setModelsLoading(false);
    }
  }, []);

  const refreshUsage = useCallback(async () => {
    if (!isTauriRuntime()) return;
    setUsageLoading(true);
    setUsageError(null);
    try {
      const nextUsage = await fetchUsage();
      setUsage(nextUsage);
      if (!nextUsage) setUsageError("Usage endpoint returned no meters.");
    } catch (error) {
      setUsage(null);
      setUsageError(toApiError(error).message);
    } finally {
      setUsageLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!tauriRuntime) {
      setKeySaved(false);
      return;
    }
    let cancelled = false;
    hasApiKey()
      .then((saved) => {
        if (cancelled) return;
        setKeySaved(saved);
        if (saved) {
          void refreshModels();
          void refreshUsage();
        }
      })
      .catch((error) => {
        if (cancelled) return;
        setKeySaved(false);
        setBanner(toApiError(error).message);
      });
    return () => { cancelled = true; };
  }, [refreshModels, refreshUsage, tauriRuntime]);

  const handleNewChat = useCallback(() => {
    if (streaming) return;
    setStore((current) => {
      const conversation = createConversation(current.selectedModel || DEFAULT_MODEL);
      return { ...current, conversations: [conversation, ...current.conversations], activeId: conversation.id };
    });
    setInput("");
  }, [streaming]);

  const handleSelectConversation = useCallback((id: string) => {
    if (streaming) return;
    setStore((current) => ({ ...current, activeId: id }));
  }, [streaming]);

  const handleDeleteConversation = useCallback((id: string) => {
    if (streaming) return;
    setStore((current) => {
      const remaining = current.conversations.filter((conversation) => conversation.id !== id);
      if (!remaining.length) {
        const conversation = createConversation(current.selectedModel || DEFAULT_MODEL);
        return { ...current, conversations: [conversation], activeId: conversation.id };
      }
      const activeId = current.activeId === id ? remaining[0].id : current.activeId;
      return { ...current, conversations: remaining, activeId };
    });
  }, [streaming]);

  const handleModelChange = useCallback((model: string) => {
    setStore((current) => {
      if (!current.activeId) return { ...current, selectedModel: model };
      return {
        ...current,
        selectedModel: model,
        conversations: current.conversations.map((conversation) =>
          conversation.id === current.activeId ? { ...conversation, model } : conversation)
      };
    });
  }, []);

  async function runStream(params: {
    conversation: Conversation;
    model: string;
    nextMessages: ChatMessage[];
    requestMessages: ProviderMessage[];
    assistantMessage: ChatMessage;
    title?: string;
  }) {
    const { conversation, model, nextMessages, requestMessages, assistantMessage, title } = params;
    const requestId = createId();
    const conversationId = conversation.id;
    const assistantId = assistantMessage.id;
    setBanner(null);
    setStore((current) => updateConversation(current, conversationId, (item) => ({
      ...item,
      model,
      title: title ?? item.title,
      messages: nextMessages,
      updatedAt: Date.now()
    })));
    setStreaming({ conversationId, requestId, messageId: assistantId });
    setStopping(false);

    const append = (field: "content" | "reasoning", text: string) => {
      if (!text) return;
      setStore((current) => updateConversation(current, conversationId, (item) => ({
        ...item,
        updatedAt: Date.now(),
        messages: item.messages.map((message) => message.id === assistantId
          ? { ...message, [field]: `${message[field] ?? ""}${text}` }
          : message)
      })));
    };

    try {
      await streamChat({
        requestId,
        sessionId: conversation.sessionId,
        model,
        messages: requestMessages
      }, {
        onDelta: (text) => append("content", text),
        onReasoning: (text) => append("reasoning", text)
      });
      const wasCancelled = cancelledRequestsRef.current.has(requestId);
      cancelledRequestsRef.current.delete(requestId);
      if (!wasCancelled) {
        setStore((current) => updateConversation(current, conversationId, (item) => {
          const message = item.messages.find((entry) => entry.id === assistantId);
          if (!message || message.error) return item;
          if (!message.content.trim()) {
            return {
              ...item,
              messages: item.messages.map((entry) => entry.id === assistantId
                ? { ...entry, error: "The model returned an empty response." }
                : entry)
            };
          }
          return item;
        }));
        void refreshUsage();
      }
    } catch (error) {
      const wasCancelled = cancelledRequestsRef.current.has(requestId) || isCancellation(error);
      cancelledRequestsRef.current.delete(requestId);
      if (!wasCancelled) {
        const message = toApiError(error).message;
        setStore((current) => updateConversation(current, conversationId, (item) => ({
          ...item,
          messages: item.messages.map((entry) => entry.id === assistantId ? { ...entry, error: message } : entry)
        })));
      }
    } finally {
      setStreaming((current) => current?.requestId === requestId ? null : current);
      setStopping(false);
    }
  }

  async function handleSend() {
    const text = input.trim();
    if (!text || streaming) return;
    if (!keySaved) {
      setSettingsOpen(true);
      return;
    }
    if (!activeConversation) {
      const conversation = createConversation(selectedModel);
      setStore((current) => ({ ...current, conversations: [conversation], activeId: conversation.id }));
      setInput(text);
      return;
    }
    const now = Date.now();
    const userMessage: ChatMessage = { id: createId(), role: "user", content: text, createdAt: now };
    const assistantMessage: ChatMessage = {
      id: createId(),
      role: "assistant",
      content: "",
      createdAt: now + 1,
      model: activeConversation.model
    };
    const nextMessages = [...activeConversation.messages, userMessage, assistantMessage];
    const requestMessages = toProviderMessages([...activeConversation.messages, userMessage]);
    const title = activeConversation.messages.some((message) => message.role === "user")
      ? activeConversation.title
      : titleFromText(text);
    setInput("");
    await runStream({
      conversation: activeConversation,
      model: activeConversation.model,
      nextMessages,
      requestMessages,
      assistantMessage,
      title
    });
  }

  function handleRetry(conversationId: string, messageId: string) {
    if (streaming) return;
    const conversation = store.conversations.find((item) => item.id === conversationId);
    if (!conversation) return;
    const index = conversation.messages.findIndex((message) => message.id === messageId);
    if (index < 0 || index !== conversation.messages.length - 1) return;
    const failed = conversation.messages[index];
    if (failed.role !== "assistant" || !failed.error) return;
    const baseMessages = conversation.messages.slice(0, index);
    if (!baseMessages.length) return;
    const assistantMessage: ChatMessage = {
      id: createId(),
      role: "assistant",
      content: "",
      createdAt: Date.now(),
      model: conversation.model
    };
    void runStream({
      conversation,
      model: conversation.model,
      nextMessages: [...baseMessages, assistantMessage],
      requestMessages: toProviderMessages(baseMessages),
      assistantMessage
    });
  }

  async function handleStop() {
    if (!streaming || stopping) return;
    setStopping(true);
    cancelledRequestsRef.current.add(streaming.requestId);
    try {
      await cancelChat(streaming.requestId);
    } catch (error) {
      cancelledRequestsRef.current.delete(streaming.requestId);
      setStopping(false);
      setBanner(toApiError(error).message);
    }
  }

  async function handleSaveKey(apiKey: string) {
    await saveApiKey(apiKey);
    setKeySaved(true);
    setBanner(null);
    await Promise.allSettled([refreshModels(), refreshUsage()]);
  }

  async function handleClearKey() {
    await clearApiKey();
    setKeySaved(false);
    setRawModels(FALLBACK_GO_MODELS);
    setModelsNote(null);
    setUsage(null);
    setUsageError(null);
  }

  const closeSettings = useCallback(() => setSettingsOpen(false), []);
  const handlePrompt = useCallback((prompt: string) => {
    if (!keySaved) {
      setSettingsOpen(true);
      return;
    }
    if (!activeConversation || streaming) return;
    const now = Date.now();
    const userMessage: ChatMessage = { id: createId(), role: "user", content: prompt, createdAt: now };
    const assistantMessage: ChatMessage = {
      id: createId(),
      role: "assistant",
      content: "",
      createdAt: now + 1,
      model: activeConversation.model
    };
    void runStream({
      conversation: activeConversation,
      model: activeConversation.model,
      nextMessages: [userMessage, assistantMessage],
      requestMessages: toProviderMessages([userMessage]),
      assistantMessage,
      title: titleFromText(prompt)
    });
  }, [activeConversation, keySaved, streaming]);

  const needsKey = keySaved === false;
  const activeStreaming = Boolean(streaming);

  return (
    <div className="app-shell">
      <Sidebar
        conversations={store.conversations}
        activeId={activeConversation?.id ?? null}
        onSelect={handleSelectConversation}
        onNew={handleNewChat}
        onDelete={handleDeleteConversation}
        keySaved={keySaved}
        onOpenSettings={() => setSettingsOpen(true)}
        usage={usage}
        usageLoading={usageLoading}
        usageError={usageError}
        onRefreshUsage={() => { void refreshUsage(); }}
        streamingConversationId={streaming?.conversationId ?? null}
      />

      <main className="main-panel">
        <header className="topbar">
          <div className="topbar-title">
            <span className="topbar-eyebrow">Conversation</span>
            <h2>{activeConversation?.title || "New chat"}</h2>
          </div>
          <div className="topbar-controls">
            <label className="model-picker">
              <span className="sr-only">Model</span>
              <select
                value={selectedModel}
                onChange={(event) => handleModelChange(event.target.value)}
                disabled={activeStreaming || modelsLoading || !keySaved}
                title={modelsNote ?? "Go model"}
              >
                {modelOptions.map((model) => (
                  <option key={model.id} value={model.id}>{formatModelLabel(model)}</option>
                ))}
              </select>
              <span className="model-caret" aria-hidden="true">▾</span>
            </label>
            <span className={`endpoint-badge${activeStreaming ? " is-live" : ""}`}>
              <span className="status-dot is-on" />
              {activeStreaming ? "Streaming" : "Go endpoint"}
            </span>
            <button type="button" className="icon-button topbar-settings" aria-label="Open settings" title="Settings" onClick={() => setSettingsOpen(true)}>
              <SettingsIcon size={18} />
            </button>
          </div>
        </header>

        {!tauriRuntime && (
          <div className="banner info" role="status">
            Browser preview mode. Run <code>npm run tauri dev</code> to use the OS keychain and call OpenCode Go.
          </div>
        )}
        {modelsNote && keySaved && (
          <div className="banner subtle" role="status">
            <span>{modelsNote}</span>
            <button type="button" className="link-button" onClick={() => setModelsNote(null)}>Dismiss</button>
          </div>
        )}
        {banner && (
          <div className="banner error" role="alert">
            <span>{banner}</span>
            <button type="button" className="link-button" onClick={() => setBanner(null)}>Dismiss</button>
          </div>
        )}

        <ChatPane
          conversation={activeConversation}
          keySaved={keySaved}
          streaming={streaming}
          stopping={stopping}
          onRetry={handleRetry}
          onOpenSettings={() => setSettingsOpen(true)}
          onExamplePrompt={handlePrompt}
        />

        <Composer
          value={input}
          onChange={setInput}
          onSend={() => { void handleSend(); }}
          onStop={() => { void handleStop(); }}
          streaming={activeStreaming}
          stopping={stopping}
          needsKey={needsKey}
          onOpenSettings={() => setSettingsOpen(true)}
        />
      </main>

      {settingsOpen && (
        <SettingsModal
          keySaved={keySaved}
          onClose={closeSettings}
          onSave={handleSaveKey}
          onClear={handleClearKey}
        />
      )}
    </div>
  );
}
