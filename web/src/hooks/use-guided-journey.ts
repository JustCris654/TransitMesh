import { useCallback, useEffect, useState, type ComponentType } from 'react'
import type { GuidanceProps } from '../components/guidance/guidance.tsx'
import { unlockSound } from '../device/signals.ts'
import { loadJourney, type GuidedJourney } from '../lib/guided-journey.ts'

/** The code of the guidance comes when it is needed: most visits only look for a journey. */
async function loadScreen(): Promise<ComponentType<GuidanceProps>> {
  return (await import('../components/guidance/guidance.tsx')).Guidance
}

/** The journey under guidance with its screen; at the start the one that was under way when the page was closed. */
export function useGuidedJourney() {
  const [guided, setGuided] = useState<{ journey: GuidedJourney; Screen: ComponentType<GuidanceProps> } | null>(null)

  const open = useCallback((journey: GuidedJourney) => {
    loadScreen().then(
      (Screen) => setGuided({ journey, Screen }),
      (error) => console.error('Guidance not loaded', error),
    )
  }, [])
  const start = useCallback(
    (journey: GuidedJourney) => {
      unlockSound()
      open(journey)
    },
    [open],
  )
  const end = useCallback(() => setGuided(null), [])

  useEffect(() => {
    const journey = loadJourney()
    if (journey) open(journey)
  }, [open])

  return { guided, start, end }
}
