import { Component, type ReactNode } from "react";

type Said = { text: string; writing: boolean };

/**
 * An answer that can't be drawn stands as its words (WEB-U-986): what throws in one answer would else take the whole
 * conversation off the page, and again after every reload. It is drawn anew with its next words and once it is finished,
 * never by itself. It loads with the parser, so a parser that couldn't load is still the page's own failure (WEB-U-744).
 */
export class WordsInstead extends Component<
  Said & { children: ReactNode },
  Said & { failed: boolean }
> {
  override state = {
    text: this.props.text,
    writing: this.props.writing,
    failed: false,
  };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  static getDerivedStateFromProps({ text, writing }: Said, state: Said) {
    return text === state.text && writing === state.writing
      ? null
      : { text, writing, failed: false };
  }
  override render() {
    return this.state.failed ? (
      <p className="message-text">{this.props.text}</p>
    ) : (
      this.props.children
    );
  }
}
