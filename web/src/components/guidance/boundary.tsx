import { Component, type ReactNode } from 'react'

/** An error while the guidance is drawn takes the guidance away and leaves the rest of the page. */
export class GuidanceBoundary extends Component<{ onError: () => void; children: ReactNode }, { hasFailed: boolean }> {
  state = { hasFailed: false }

  static getDerivedStateFromError() {
    return { hasFailed: true }
  }

  componentDidCatch() {
    this.props.onError()
  }

  render() {
    return this.state.hasFailed ? null : this.props.children
  }
}
