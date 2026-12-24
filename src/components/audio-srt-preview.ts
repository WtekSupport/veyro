import { convertFileSrc } from "@tauri-apps/api/core";
import {
  parseSrtPreview,
  type AudioSrtCueWord,
  type AudioSrtSpeakerInfo,
  type SrtPreviewCue,
} from "../api";
import { t } from "../i18n";
import { escapeHtml } from "../lib/html";

/** Short mm:ss clock for the audio player (not SRT timestamp syntax). */
function formatPreviewClock(ms: number): string {
  const value = Math.max(0, Math.floor(ms));
  const minutes = Math.floor(value / 60_000);
  const seconds = Math.floor((value % 60_000) / 1_000);
  const millis = value % 1_000;
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}.${String(millis).padStart(3, "0").slice(0, 2)}`;
}

type PreviewCue = SrtPreviewCue & { speakerId?: number | null };

export const AUDIO_SRT_SPEAKER_COLOR_COUNT = 8;

function normalizeToken(text: string): string {
  return text
    .toLowerCase()
    .replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
}

function normalizeLineWordsKey(text: string): string {
  return text
    .toLowerCase()
    .split(/\s+/)
    .map((token) => normalizeToken(token))
    .filter(Boolean)
    .join(" ");
}

function subtitleLineTokens(lines: string[]): string[][] {
  return lines.map((line) => line.trim().split(/\s+/).filter(Boolean));
}

function timedWordMatchesToken(wordText: string, token: string): boolean {
  const word = normalizeToken(wordText);
  const target = normalizeToken(token);
  if (!word || !target) {
    return word === target;
  }
  if (word === target) {
    return true;
  }
  if (word.length > target.length) {
    return word.includes(target);
  }
  return target.includes(word);
}

/** Merged STT token already covered a following SRT token (e.g. «мыже» after «мы»). */
function tokenCoveredByPreviousWord(previousWordText: string, token: string): boolean {
  const word = normalizeToken(previousWordText);
  const target = normalizeToken(token);
  if (!word || !target || word === target) {
    return false;
  }
  return word.includes(target);
}

function groupByTokenCounts(
  tokenCounts: number[],
  words: AudioSrtCueWord[],
): AudioSrtCueWord[][] {
  const groups: AudioSrtCueWord[][] = [];
  let index = 0;
  for (const count of tokenCounts) {
    groups.push(words.slice(index, index + count));
    index += count;
  }
  if (index < words.length && groups.length > 0) {
    groups[groups.length - 1].push(...words.slice(index));
  }
  return groups;
}

/** Split timed words across SRT cue lines (respects manual line breaks in the textarea). */
export function groupCueWordsByLines(
  lines: string[],
  words: AudioSrtCueWord[],
): AudioSrtCueWord[][] {
  if (lines.length === 0) {
    return words.length > 0 ? [words] : [];
  }
  if (words.length === 0) {
    return lines.map(() => []);
  }

  const tokensByLine = subtitleLineTokens(lines);
  const tokenCounts = tokensByLine.map((tokens) => tokens.length);
  const expectedTokens = tokenCounts.reduce((sum, count) => sum + count, 0);

  if (expectedTokens === words.length) {
    return groupByTokenCounts(tokenCounts, words);
  }

  const groups: AudioSrtCueWord[][] = tokensByLine.map(() => []);
  let wordIndex = 0;
  let lastAssignedWordText: string | null = null;

  for (let lineIndex = 0; lineIndex < tokensByLine.length; lineIndex += 1) {
    for (const token of tokensByLine[lineIndex] ?? []) {
      if (
        lastAssignedWordText &&
        tokenCoveredByPreviousWord(lastAssignedWordText, token)
      ) {
        continue;
      }
      if (wordIndex >= words.length) {
        break;
      }

      const start = wordIndex;
      wordIndex += 1;
      let builtKey = normalizeLineWordsKey(
        words.slice(start, wordIndex).map((word) => word.text).join(" "),
      );
      const targetKey = normalizeLineWordsKey(token);

      while (wordIndex < words.length && builtKey !== targetKey) {
        const withNext = normalizeLineWordsKey(
          words
            .slice(start, wordIndex + 1)
            .map((word) => word.text)
            .join(" "),
        );
        if (withNext === targetKey) {
          wordIndex += 1;
          builtKey = withNext;
          break;
        }
        const lastWord = words[wordIndex - 1];
        if (lastWord && timedWordMatchesToken(lastWord.text, token)) {
          break;
        }
        wordIndex += 1;
        builtKey = normalizeLineWordsKey(
          words.slice(start, wordIndex).map((word) => word.text).join(" "),
        );
      }

      const chunk = words.slice(start, wordIndex);
      groups[lineIndex].push(...chunk);
      lastAssignedWordText = chunk[chunk.length - 1]?.text ?? null;
    }
  }

  if (wordIndex < words.length && groups.length > 0) {
    groups[groups.length - 1].push(...words.slice(wordIndex));
  }
  return groups;
}

function renderKaraokeWordsHtml(lines: string[], words: AudioSrtCueWord[]): string {
  const grouped = groupCueWordsByLines(lines, words);
  let wordIndex = 0;
  const renderWord = (word: AudioSrtCueWord): string => {
    const html = `<span class="audio-srt-preview-word" data-word-index="${wordIndex}">${escapeHtml(word.text)}</span>`;
    wordIndex += 1;
    return html;
  };

  return grouped
    .map((lineWords) => {
      const inner = lineWords.map((word) => renderWord(word)).join("");
      return `<span class="audio-srt-preview-line">${inner}</span>`;
    })
    .join("");
}

export function speakerColorIndex(speakerId: number | null | undefined): number | null {
  if (speakerId === null || speakerId === undefined || !Number.isFinite(speakerId)) {
    return null;
  }
  return Math.abs(Math.trunc(speakerId)) % AUDIO_SRT_SPEAKER_COLOR_COUNT;
}

export interface AudioSrtPreviewUpdate {
  audioPath: string | null;
  srtText: string;
  globalOffsetMs: number;
  visible: boolean;
  speakers?: AudioSrtSpeakerInfo[];
  cueSpeakerIds?: Array<number | null>;
  cueWords?: AudioSrtCueWord[][];
  karaokeHighlight?: boolean;
  onSpeakerBadgeClick?: (speakerId: number, label: string) => void;
}

export interface AudioSrtPreviewController {
  update: (state: AudioSrtPreviewUpdate) => void;
  destroy: () => void;
}

function escapeAttr(value: string): string {
  return value.replaceAll("&", "&amp;").replaceAll('"', "&quot;");
}

export function createAudioSrtPreview(): AudioSrtPreviewController & {
  element: HTMLElement;
} {
  const root = document.createElement("section");
  root.className = "audio-srt-preview";
  root.setAttribute("aria-label", t("tools.audioSrt.previewTitle"));

  root.innerHTML = `
    <div class="audio-srt-preview-stage" aria-live="polite">
      <div class="audio-srt-preview-subtitle-slot">
        <p class="audio-srt-preview-subtitle" data-subtitle-text></p>
      </div>
      <p class="audio-srt-preview-subtitle-meta" data-subtitle-meta></p>
    </div>
    <div class="audio-srt-timeline" data-timeline role="slider" tabindex="0" aria-label="${escapeAttr(t("tools.audioSrt.previewTimeline"))}">
      <div class="audio-srt-timeline-track" data-track></div>
      <div class="audio-srt-timeline-playhead" data-playhead></div>
    </div>
    <div class="audio-srt-preview-controls">
      <button type="button" class="btn btn-secondary btn-compact audio-srt-preview-play" data-play aria-label="${escapeAttr(t("tools.audioSrt.previewPlay"))}">▶</button>
      <input type="range" class="audio-srt-preview-seek" data-seek min="0" max="1000" value="0" step="1" />
      <span class="audio-srt-preview-time" data-time>00:00.00 / 00:00.00</span>
    </div>
    <audio class="audio-srt-preview-audio" data-audio preload="metadata"></audio>
  `;

  const subtitleEl = root.querySelector<HTMLElement>("[data-subtitle-text]")!;
  const subtitleMetaEl = root.querySelector<HTMLElement>("[data-subtitle-meta]")!;
  const trackEl = root.querySelector<HTMLElement>("[data-track]")!;
  const timelineEl = root.querySelector<HTMLElement>("[data-timeline]")!;
  const playheadEl = root.querySelector<HTMLElement>("[data-playhead]")!;
  const playBtn = root.querySelector<HTMLButtonElement>("[data-play]")!;
  const seekEl = root.querySelector<HTMLInputElement>("[data-seek]")!;
  const timeEl = root.querySelector<HTMLElement>("[data-time]")!;
  const audio = root.querySelector<HTMLAudioElement>("[data-audio]")!;

  let cues: PreviewCue[] = [];
  let parseCacheKey = "";
  let parseDebounceId: ReturnType<typeof setTimeout> | null = null;
  let pendingCueSpeakerIds: Array<number | null> = [];
  let speakers: AudioSrtSpeakerInfo[] = [];
  let onSpeakerBadgeClick: AudioSrtPreviewUpdate["onSpeakerBadgeClick"];
  let loadedPath: string | null = null;
  let durationMs = 0;
  let rafId = 0;
  let seekDragging = false;
  let lastSubtitleKey: string | null = null;
  let cueWords: AudioSrtCueWord[][] = [];
  let karaokeHighlight = false;

  const labelForSpeaker = (speakerId: number | null | undefined): string | null => {
    if (speakerId === null || speakerId === undefined) {
      return null;
    }
    return speakers.find((speaker) => speaker.id === speakerId)?.label ?? null;
  };

  const currentMs = (): number => audio.currentTime * 1000;

  const activeCue = (timeMs: number): PreviewCue | null => {
    for (const cue of cues) {
      if (timeMs >= cue.startMs && timeMs < cue.endMs) {
        return cue;
      }
    }
    return null;
  };

  const applyCueSpeakerColor = (block: HTMLElement, speakerId: number | null | undefined): void => {
    const colorIndex = speakerColorIndex(speakerId);
    if (colorIndex === null) {
      block.classList.remove("audio-srt-timeline-cue--speaker");
      block.style.removeProperty("--cue-speaker");
      return;
    }
    block.classList.add("audio-srt-timeline-cue--speaker");
    block.style.setProperty("--cue-speaker", `var(--audio-srt-speaker-${colorIndex})`);
  };

  const renderTimeline = (): void => {
    trackEl.replaceChildren();
    if (durationMs <= 0) {
      return;
    }
    for (const cue of cues) {
      const left = (cue.startMs / durationMs) * 100;
      const width = Math.max(((cue.endMs - cue.startMs) / durationMs) * 100, 0.4);
      const block = document.createElement("button");
      block.type = "button";
      block.className = "audio-srt-timeline-cue";
      block.style.left = `${left}%`;
      block.style.width = `${width}%`;
      const speakerLabel = labelForSpeaker(cue.speakerId);
      block.title = speakerLabel
        ? `${speakerLabel} · ${cue.startSrt} --> ${cue.endSrt}`
        : `${cue.startSrt} --> ${cue.endSrt}`;
      block.dataset.cueStart = String(cue.startMs);
      applyCueSpeakerColor(block, cue.speakerId);
      block.addEventListener("click", (event) => {
        event.stopPropagation();
        seekToMs(Number(block.dataset.cueStart ?? 0));
      });
      trackEl.appendChild(block);
    }
  };

  const highlightActiveCue = (timeMs: number): void => {
    const blocks = trackEl.querySelectorAll<HTMLElement>(".audio-srt-timeline-cue");
    blocks.forEach((block) => {
      const start = Number(block.dataset.cueStart ?? 0);
      const cue = cues.find((item) => item.startMs === start);
      const active =
        cue !== undefined && timeMs >= cue.startMs && timeMs < cue.endMs;
      block.classList.toggle("audio-srt-timeline-cue--active", active);
    });
  };

  const highlightActiveWords = (timeMs: number, cue: PreviewCue | null): void => {
    if (!karaokeHighlight || !cue) {
      return;
    }
    const words = cueWords[cue.index - 1];
    if (!words?.length) {
      return;
    }
    const spans = subtitleEl.querySelectorAll<HTMLElement>(".audio-srt-preview-word");
    spans.forEach((span, index) => {
      const word = words[index];
      const active =
        word !== undefined && timeMs >= word.startMs && timeMs < word.endMs;
      span.classList.toggle("audio-srt-preview-word--active", active);
    });
  };

  const updateSubtitle = (timeMs: number): void => {
    const cue = activeCue(timeMs);
    if (!cue) {
      if (lastSubtitleKey === "empty") {
        highlightActiveWords(timeMs, cue);
        return;
      }
      lastSubtitleKey = "empty";
      subtitleEl.textContent = t("tools.audioSrt.previewNoSubtitle");
      subtitleEl.classList.add("audio-srt-preview-subtitle--empty");
      subtitleMetaEl.replaceChildren();
      subtitleMetaEl.classList.add("audio-srt-preview-subtitle-meta--empty");
      return;
    }

    const speakerId = cue.speakerId;
    const speakerLabel = labelForSpeaker(speakerId);
    const colorIndex = speakerColorIndex(speakerId);
    const words = cueWords[cue.index - 1];
    const karaokeWords =
      karaokeHighlight && words !== undefined && words.length > 0;
    const key = `${cue.index}|${cue.startMs}|${cue.endMs}|${cue.lines.join("\n")}|${speakerId ?? ""}|${speakerLabel ?? ""}|${karaokeWords ? "k" : "p"}`;
    if (key !== lastSubtitleKey) {
      lastSubtitleKey = key;

      subtitleEl.classList.remove("audio-srt-preview-subtitle--empty");
      if (karaokeWords && words) {
        subtitleEl.classList.add("audio-srt-preview-subtitle--karaoke");
        subtitleEl.innerHTML = renderKaraokeWordsHtml(cue.lines, words);
      } else {
        subtitleEl.classList.remove("audio-srt-preview-subtitle--karaoke");
        subtitleEl.innerHTML = cue.lines.map((line) => escapeHtml(line)).join("<br />");
      }
      subtitleMetaEl.classList.remove("audio-srt-preview-subtitle-meta--empty");
      subtitleMetaEl.replaceChildren();

      if (speakerLabel !== null && speakerId !== null && speakerId !== undefined && colorIndex !== null) {
        const badge = document.createElement("button");
        badge.type = "button";
        badge.className = "audio-srt-speaker-badge";
        badge.style.setProperty("--badge-speaker", `var(--audio-srt-speaker-${colorIndex})`);
        badge.textContent = speakerLabel;
        badge.title = t("tools.audioSrt.renameSpeaker");
        badge.setAttribute("aria-label", t("tools.audioSrt.renameSpeaker"));
        badge.addEventListener("click", (event) => {
          event.preventDefault();
          event.stopPropagation();
          onSpeakerBadgeClick?.(speakerId, speakerLabel);
        });
        subtitleMetaEl.appendChild(badge);
        subtitleMetaEl.appendChild(document.createTextNode(" · "));
      }

      const metaText = document.createElement("span");
      metaText.textContent = `#${cue.index} · ${cue.startSrt} --> ${cue.endSrt}`;
      subtitleMetaEl.appendChild(metaText);
    }

    highlightActiveWords(timeMs, cue);
  };

  const syncChrome = (): void => {
    durationMs = Number.isFinite(audio.duration) ? audio.duration * 1000 : durationMs;
    const timeMs = seekDragging && durationMs > 0
      ? (Number(seekEl.value) / 1000) * durationMs
      : currentMs();
    const pct = seekDragging
      ? Number(seekEl.value)
      : durationMs > 0
        ? Math.min(1000, Math.round((timeMs / durationMs) * 1000))
        : 0;
    if (!seekDragging) {
      seekEl.value = String(pct);
    }
    playheadEl.style.left = `${(pct / 1000) * 100}%`;
    timeEl.textContent = `${formatPreviewClock(timeMs)} / ${formatPreviewClock(durationMs)}`;
    highlightActiveCue(timeMs);
    updateSubtitle(timeMs);
  };

  const tick = (): void => {
    syncChrome();
    if (!audio.paused) {
      rafId = requestAnimationFrame(tick);
    }
  };

  const seekToMs = (ms: number): void => {
    if (!Number.isFinite(audio.duration) || audio.duration <= 0) {
      return;
    }
    audio.currentTime = Math.min(Math.max(0, ms / 1000), audio.duration);
    syncChrome();
  };

  playBtn.addEventListener("click", () => {
    if (audio.paused) {
      void audio.play();
      cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(tick);
      playBtn.textContent = "⏸";
      playBtn.setAttribute("aria-label", t("tools.audioSrt.previewPause"));
    } else {
      audio.pause();
      playBtn.textContent = "▶";
      playBtn.setAttribute("aria-label", t("tools.audioSrt.previewPlay"));
    }
  });

  seekEl.addEventListener("pointerdown", () => {
    seekDragging = true;
  });
  const endSeekDrag = (): void => {
    if (!seekDragging) {
      return;
    }
    seekDragging = false;
    syncChrome();
  };
  seekEl.addEventListener("pointerup", endSeekDrag);
  seekEl.addEventListener("pointercancel", endSeekDrag);
  seekEl.addEventListener("change", endSeekDrag);

  seekEl.addEventListener("input", () => {
    if (durationMs <= 0) {
      return;
    }
    seekDragging = true;
    const ratio = Number(seekEl.value) / 1000;
    audio.currentTime = (durationMs * ratio) / 1000;
    syncChrome();
  });

  timelineEl.addEventListener("click", (event) => {
    if (durationMs <= 0) {
      return;
    }
    const rect = timelineEl.getBoundingClientRect();
    const ratio = (event.clientX - rect.left) / rect.width;
    seekToMs(durationMs * Math.max(0, Math.min(1, ratio)));
  });

  timelineEl.addEventListener("keydown", (event) => {
    if (durationMs <= 0) {
      return;
    }
    const step = event.shiftKey ? 5000 : 500;
    if (event.key === "ArrowRight") {
      event.preventDefault();
      seekToMs(currentMs() + step);
    } else if (event.key === "ArrowLeft") {
      event.preventDefault();
      seekToMs(currentMs() - step);
    }
  });

  audio.addEventListener("loadedmetadata", () => {
    durationMs = audio.duration * 1000;
    renderTimeline();
    syncChrome();
  });

  audio.addEventListener("timeupdate", () => {
    if (audio.paused) {
      syncChrome();
    }
  });

  audio.addEventListener("ended", () => {
    playBtn.textContent = "▶";
    playBtn.setAttribute("aria-label", t("tools.audioSrt.previewPlay"));
    cancelAnimationFrame(rafId);
    syncChrome();
  });

  const applySpeakerIds = (cueSpeakerIds: Array<number | null>): void => {
    if (cueSpeakerIds.length === 0) {
      return;
    }
    cues.forEach((cue, index) => {
      cue.speakerId = cueSpeakerIds[index] ?? null;
    });
  };

  let pendingParseText = "";
  let pendingParseOffsetMs = 0;

  const scheduleParse = (srtText: string, globalOffsetMs: number): void => {
    pendingParseText = srtText;
    pendingParseOffsetMs = globalOffsetMs;
    const cacheKey = `${globalOffsetMs}\0${srtText}`;
    if (cacheKey === parseCacheKey) {
      applySpeakerIds(pendingCueSpeakerIds);
      return;
    }
    if (parseDebounceId !== null) {
      clearTimeout(parseDebounceId);
    }
    parseDebounceId = setTimeout(() => {
      parseDebounceId = null;
      const text = pendingParseText;
      const offsetMs = pendingParseOffsetMs;
      const requestKey = `${offsetMs}\0${text}`;
      void parseSrtPreview(text, offsetMs)
        .then((parsed) => {
          if (`${pendingParseOffsetMs}\0${pendingParseText}` !== requestKey) {
            return;
          }
          parseCacheKey = requestKey;
          cues = parsed.map((cue) => ({ ...cue }));
          applySpeakerIds(pendingCueSpeakerIds);
          lastSubtitleKey = null;
          renderTimeline();
          syncChrome();
        })
        .catch(() => {
          if (`${pendingParseOffsetMs}\0${pendingParseText}` !== requestKey) {
            return;
          }
          parseCacheKey = requestKey;
          cues = [];
          lastSubtitleKey = null;
          renderTimeline();
          syncChrome();
        });
    }, 120);
  };

  const update = (state: AudioSrtPreviewUpdate): void => {
    root.hidden = !state.visible;
    if (!state.visible) {
      audio.pause();
      return;
    }

    // SRT from the tool already includes global offset in timestamps — do not add twice.
    const globalOffsetMs = 0;
    void state.globalOffsetMs;
    speakers = state.speakers ?? [];
    onSpeakerBadgeClick = state.onSpeakerBadgeClick;
    lastSubtitleKey = null;
    cueWords = state.cueWords ?? [];
    karaokeHighlight = Boolean(state.karaokeHighlight);
    pendingCueSpeakerIds = state.cueSpeakerIds ?? [];
    scheduleParse(state.srtText, globalOffsetMs);

    if (state.audioPath && state.audioPath !== loadedPath) {
      loadedPath = state.audioPath;
      audio.pause();
      audio.src = convertFileSrc(state.audioPath);
      audio.load();
      playBtn.textContent = "▶";
    }

    if (Number.isFinite(audio.duration) && audio.duration > 0) {
      durationMs = audio.duration * 1000;
      renderTimeline();
    }

    syncChrome();
  };

  const destroy = (): void => {
    cancelAnimationFrame(rafId);
    audio.pause();
    audio.removeAttribute("src");
    root.remove();
  };

  return {
    element: root,
    update,
    destroy,
  };
}

export function mountAudioSrtPreview(
  slot: HTMLElement,
  controller: AudioSrtPreviewController & { element: HTMLElement },
): void {
  if (controller.element.parentElement !== slot) {
    slot.replaceChildren(controller.element);
  }
}
