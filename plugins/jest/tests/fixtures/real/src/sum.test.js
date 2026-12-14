const { sum, sign } = require('./sum');

describe('sum', () => {
  it('adds', () => {
    expect(sum(1, 2)).toBe(3);
  });

  test('fails', () => {
    expect(sum(1, 1)).toBe(3);
  });

  test.each([
    [1, 1, 2],
    [2, 2, 4],
  ])('adds %i + %i', (a, b, expected) => {
    expect(sum(a, b)).toBe(expected);
  });

  test.skip('skipped', () => {});

  test(`template ${1 + 1}`, () => {
    expect(sign(1)).toBe(1);
  });
});

test('top level', () => {
  console.log('hello from top level');
  expect(sign(1)).toMatchSnapshot();
});
