import type { MapLibreMap } from 'maplibre-gl'
import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react'
import type { Direction } from '../../api/contract.ts'
import { isSoundLocked, unlockSound } from '../../device/signals.ts'
import { SIGNALS } from '../../guidance/messages.ts'
import { isRecordingWanted } from '../../guidance/recorder.ts'
import type { SessionEvent, SessionView } from '../../guidance/session.ts'
import { CLOSE_AFTER_S } from '../../guidance/settings.ts'
import { hasSignal, isAboard, nameVehicle, type GuidanceState, type Placement } from '../../guidance/state.ts'
import { describe, describePlacement, listNotes, listRideStops, type View } from '../../guidance/view.ts'
import { useGuidance } from '../../hooks/use-guidance.ts'
import { useGuidanceMap } from '../../hooks/use-guidance-map.ts'
import { deleteJourney, type GuidedJourney } from '../../lib/guided-journey.ts'
import { getLineLabel, resolveLegColors } from '../../lib/legs.ts'
import { getDepartureTime, getLiveStatus } from '../../lib/realtime.ts'
import { ItinerarySummary } from '../itinerary-list.tsx'
import { LegChips, LineChip } from '../leg-chips.tsx'
import { LiveBadge } from '../live-badge.tsx'
import { RecorderControls } from './recorder-controls.tsx'

/** A message stays under the instruction for so long. */
const MESSAGE_MS = 12_000

export interface GuidanceProps {
  journey: GuidedJourney
  map: MapLibreMap | null
  onClose: () => void
}

/** Guides through a journey. Whoever records it has a track to export before the end. */
export function Guidance({ journey, map, onClose }: GuidanceProps) {
  const [isEnded, setIsEnded] = useState(false)
  const handleEnd = useCallback(() => {
    deleteJourney()
    if (isRecordingWanted()) setIsEnded(true)
    else onClose()
  }, [onClose])
  if (isEnded) return <EndScreen onClose={onClose} />
  return <JourneyScreen journey={journey} map={map} onEnd={handleEnd} />
}

/** The screen of a journey under way: one instruction at a time, over the map. */
function JourneyScreen({ journey, map, onEnd }: Omit<GuidanceProps, 'onClose'> & { onEnd: () => void }) {
  const { view, send, setRecording } = useGuidance(journey)
  const { isFollowing, follow } = useGuidanceMap({ map, state: view?.state ?? null })
  const state = view?.state
  const screen = state && describe(state)
  const isOver = state?.phase === 'done' && state.nowMs - state.phaseMs > CLOSE_AFTER_S * 1000

  useEffect(() => {
    if (isOver) onEnd()
  }, [isOver, onEnd])

  // Any tap lets the browser play sounds, also on the map: after the page was loaded again it needs one. Of a finger only the end counts.
  useEffect(() => {
    document.addEventListener('pointerdown', unlockSound)
    document.addEventListener('pointerup', unlockSound)
    return () => {
      document.removeEventListener('pointerdown', unlockSound)
      document.removeEventListener('pointerup', unlockSound)
    }
  }, [])

  return (
    <section className={`guidance${screen?.isAlert ? ' guidance--alert' : ''}`} aria-label="Guida del viaggio">
      {!isFollowing && (
        <button type="button" className="button guidance__follow" onClick={follow}>
          <span aria-hidden="true">◎</span> Centra su di me
        </button>
      )}
      <header className="guidance__header">
        <span className="guidance__context">{screen?.context}</span>
        {state?.phase !== 'done' && isRecordingWanted() && <span className="guidance__recording">● Registro</span>}
        <button type="button" className="button guidance__end" onClick={onEnd}>
          {state?.phase === 'done' ? 'Chiudi' : 'Termina'}
        </button>
      </header>
      {view && screen && <Instruction view={view} screen={screen} send={send} />}
      {state && <Journey state={state} />}
      {state?.phase === 'ready' && <RecorderControls onChange={setRecording} />}
      {state?.phase === 'done' && <RecorderControls />}
    </section>
  )
}

function Instruction({ view, screen, send }: { view: SessionView; screen: View; send: (event: SessionEvent) => void }) {
  const { state, message, isPositionAllowed, isScreenKept, isSearchFailed } = view
  const { title, figure, details, arrow, rideIndex, taps } = screen
  const signal = message && state.nowMs - message.atMs < MESSAGE_MS ? SIGNALS[message.id] : null
  const notes = [
    ...(isPositionAllowed === false ? [describeDenied(state.phase === 'ready')] : listNotes(state, isPositionAllowed === true)),
    ...(isSearchFailed && state.search ? ['Nessuna risposta: riprovo tra poco.'] : []),
    ...(!isScreenKept && state.phase !== 'done' ? ['Lo schermo può spegnersi da solo: tienilo acceso, o non posso avvisarti.'] : []),
    ...(isSoundLocked() && state.phase !== 'done' ? ['Tocca lo schermo per attivare il suono.'] : []),
  ]

  // The button that opened the guidance is gone: who does not see the screen starts from the instruction.
  const titleRef = useRef<HTMLHeadingElement>(null)
  useEffect(() => titleRef.current?.focus(), [])

  return (
    <>
      <div className="guidance__instruction">
        {rideIndex !== null && <RideSign state={state} index={rideIndex} />}
        <h2 ref={titleRef} tabIndex={-1} className={rideIndex === null ? undefined : 'guidance__title--small'}>
          {arrow && (
            <span className="guidance__arrow" aria-hidden="true" style={{ rotate: `${ARROW_DEGREES[arrow]}deg` }}>
              ↑
            </span>
          )}
          {title}
        </h2>
        {figure && <p className="guidance__figure">{figure}</p>}
        {details.map((detail) => (
          <p key={detail} className="guidance__detail">
            {detail}
          </p>
        ))}
      </div>
      {signal?.isNews && <p className="guidance__message">{message?.text}</p>}
      {/* Two regions: a screen reader is interrupted only by what cannot wait. */}
      <p className="visually-hidden" aria-live="assertive">
        {signal?.isUrgent && message?.text}
      </p>
      <p className="visually-hidden" aria-live="polite">
        {signal && !signal.isUrgent ? message?.text : state.lost?.reason === 'early' && title}
      </p>
      <div className="guidance__answers" aria-live="polite">
        {state.question && <Question state={state} question={state.question} taps={taps} send={send} />}
      </div>
      {!state.question && taps.length > 0 && (
        <div className="guidance__taps guidance__taps--fixed">
          {taps.map(({ tap, label }) => (
            <button key={tap} type="button" className="button guidance__tap" onClick={() => send({ type: 'tap', tap })}>
              {label}
            </button>
          ))}
        </div>
      )}
      <div className="guidance__answers" aria-live="polite">
        {state.proposals && state.proposals.length > 0 && (
          <div className="guidance__proposals">
            {!state.isWayNeeded && <p className="guidance__note">Arrivi prima così:</p>}
            {state.proposals.map((itinerary, index) => (
              <button key={`${index}-${itinerary.departure}`} type="button" className="itinerary-card" onClick={() => send({ type: 'choose', index })}>
                <ItinerarySummary itinerary={itinerary} referenceDate={null} />
                <LegChips legs={itinerary.legs} />
                {isAboard(state) && itinerary.legs[0].trip_id === state.itinerary.legs[state.legIndex].trip_id && <span className="guidance__detail">Resta a bordo e scendi a {itinerary.legs[0].to.name}</span>}
              </button>
            ))}
          </div>
        )}
      </div>
      {notes.map((note) => (
        <p key={note} className="guidance__note guidance__note--warning">
          {note}
        </p>
      ))}
      {state.phase === 'ready' && (
        <p className="guidance__note">Tieni l'app aperta: con lo schermo bloccato non posso avvisarti. Guarda la strada e i cartelli prima del telefono.</p>
      )}
    </>
  )
}

const ARROW_DEGREES: Record<Direction, number> = { straight: 0, slight_right: 45, right: 90, sharp_right: 135, slight_left: -45, left: -90, sharp_left: -135 }

/** The way out is said once, before leaving. */
function describeDenied(isLong: boolean) {
  if (!isSecureContext) return "La posizione funziona solo con un indirizzo HTTPS: seguo l'orario e i tuoi tocchi."
  return `Posizione non consentita: seguo l'orario e i tuoi tocchi.${isLong ? ' Puoi consentirla nelle impostazioni del browser per questo sito.' : ''}`
}

/** Line and headsign as they are written on the vehicle. */
function RideSign({ state, index }: { state: GuidanceState; index: number }) {
  const leg = state.itinerary.legs[index]
  return (
    <div className="guidance__sign">
      <LineChip mode={leg.mode} label={leg.mode === 'rail' ? nameVehicle(state, index).replace(/^treno /, '') : getLineLabel(leg)} colors={resolveLegColors(leg)} />
      <strong>{leg.headsign}</strong>
      <LiveBadge status={getLiveStatus(getDepartureTime(leg))} />
    </div>
  )
}

/** After a time without the page, or a late start: where the traveller is now. */
function Question({ state, question, taps, send }: { state: GuidanceState; question: { options: Placement[]; isClear: boolean }; taps: View['taps']; send: (event: SessionEvent) => void }) {
  const current = { phase: state.phase, legIndex: state.legIndex }
  return (
    <div className="guidance__question" role="group" aria-label="Dove sei?">
      <p>
        Per guidarti devo sapere dove sei. {question.isClear ? describePlacement(state, current).question : 'Dove sei adesso?'}
      </p>
      <div className="guidance__taps">
        {question.isClear ? (
          <>
            <button type="button" className="button guidance__tap" onClick={() => send({ type: 'tap', tap: 'confirm' })}>
              Sì
            </button>
            {taps.map(({ tap, label }) => (
              <button key={tap} type="button" className="button guidance__tap" onClick={() => send({ type: 'tap', tap })}>
                {label}
              </button>
            ))}
          </>
        ) : (
          question.options.map((placement) => (
            <button key={`${placement.phase}-${placement.legIndex}`} type="button" className="button guidance__tap" onClick={() => send({ type: 'place', placement })}>
              {describePlacement(state, placement).answer}
            </button>
          ))
        )}
      </div>
    </div>
  )
}

/** On board the stops to come, else the legs of the journey. */
function Journey({ state }: { state: GuidanceState }) {
  if (state.phase === 'done' || state.lost) return null
  if (!isAboard(state)) return <LegChips legs={state.itinerary.legs.slice(state.legIndex)} />
  const { stops, share } = listRideStops(state)
  return (
    <ol className={`guidance__stops${hasSignal(state) ? '' : ' guidance__stops--guessed'}`} style={{ '--line': resolveLegColors(state.itinerary.legs[state.legIndex]).color, '--share': share } as CSSProperties}>
      {stops.map((stop, index) => (
        // A loop line can call at the same stop twice.
        <li key={`${index}-${stop.name}`} className={stop.isPassed ? 'is-passed' : index === stops.length - 1 ? 'is-target' : undefined}>
          {index === 0 && <span className="guidance__vehicle" aria-hidden="true" />}
          <span className="guidance__stop-time">{stop.time}</span>
          {stop.isSkipped ? <s>{stop.name}</s> : <span>{stop.name}</span>}
        </li>
      ))}
    </ol>
  )
}

function EndScreen({ onClose }: { onClose: () => void }) {
  return (
    <section className="guidance" aria-label="Guida terminata">
      <header className="guidance__header">
        <span className="guidance__context">Guida terminata</span>
        <button type="button" className="button guidance__end" onClick={onClose}>
          Chiudi
        </button>
      </header>
      <RecorderControls />
    </section>
  )
}
