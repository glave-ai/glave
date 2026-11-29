import { keptSteps } from '../testing/fixtures';
import { type CallItem, threadItems } from './conversation';
import { NO_STEPS, stepping, stepsOf, turnParts } from './runs';
import type { Turn } from './turns';

describe('runs', () => {
  it('finds each call’s run as the server told it, and the replies', () => {
    const steps = stepsOf({
      runs: [
        { first: 3, calls: ['a', 'b'], sentence: 'Ran 2 commands' },
        { first: 7, calls: ['c'], sentence: 'Read 1 file' },
      ],
      replies: [9],
    });
    expect(steps.runs.get('b')).toEqual({ key: 'run-3', sentence: 'Ran 2 commands' });
    expect(steps.runs.get('c')).toEqual({ key: 'run-7', sentence: 'Read 1 file' });
    expect([...steps.replies]).toEqual([9]);
  });

  it('draws no empty message for a step that only calls tools, first in its turn or after a run', () => {
    // A turn's parts, after the person's message, as a turn's results take them.
    const items = threadItems(keptSteps('Both say hi.')).slice(1);
    const shown = turnParts(items, NO_STEPS, new Map()).flatMap((part) =>
      part.kind === 'run' ? part.items : [part.item],
    );
    expect(shown.map((item) => (item.kind === 'message' ? item.text : item.kind))).toEqual([
      'call',
      'call',
      'Both say hi.',
    ]);
  });

  it('asks again as calls are asked for and end, and as a turn ends, once there is any call', () => {
    const turn = (items: Turn['items'], ended = false): Turn => ({
      key: 't',
      items,
      startSeq: 1,
      took: null,
      started: null,
      model: null,
      scheduled: null,
      result: ended ? { outcome: 'completed' } : null,
      ended: null,
    });
    const call = (status: CallItem['status']): CallItem => ({
      kind: 'call',
      key: 'call-a',
      seq: 2,
      call: 'a',
      tool: 'bash',
      summary: 'bash: ls',
      status,
      output: '',
      images: [],
    });
    expect(stepping([turn([], true)])).toBeNull();
    const running = stepping([turn([call('running')])]);
    const done = stepping([turn([call('done')])]);
    const ended = stepping([turn([call('done')], true)]);
    expect(new Set([running, done, ended]).size).toBe(3);
    expect(running).not.toBeNull();
  });
});
