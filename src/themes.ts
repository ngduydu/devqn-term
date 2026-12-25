import type { ITheme } from '@xterm/xterm';

const make = (
  background: string,
  foreground: string,
  cursor: string,
  selectionBackground: string,
  c: string
): ITheme => {
  const [
    black,
    red,
    green,
    yellow,
    blue,
    magenta,
    cyan,
    white,
    brightBlack,
    brightRed,
    brightGreen,
    brightYellow,
    brightBlue,
    brightMagenta,
    brightCyan,
    brightWhite
  ] = c.split(' ').map(x => '#' + x);
  return {
    background,
    foreground,
    cursor,
    selectionBackground,
    black,
    red,
    green,
    yellow,
    blue,
    magenta,
    cyan,
    white,
    brightBlack,
    brightRed,
    brightGreen,
    brightYellow,
    brightBlue,
    brightMagenta,
    brightCyan,
    brightWhite
  };
};

export const themes: Record<string, { name: string; colors: ITheme }> = {
  devqn: {
    name: 'DevQN',
    colors: make(
      '#12181b',
      '#d7e0e2',
      '#fdba74',
      '#2f6f73',
      '1d262a f2777a 8fd18a ecc479 6cb2f0 cf9bea 5fd0c5 d7e0e2 6d7f86 ff9a9c b0e8a9 ffdc9a 97ccff e4bcf7 92ebe2 ffffff'
    )
  },
  midnight: {
    name: 'Midnight',
    colors: make(
      '#0b1020',
      '#cdd6f4',
      '#f5c2e7',
      '#34406b',
      '1a2138 f38ba8 a6e3a1 f9e2af 89b4fa cba6f7 94e2d5 bac2de 5b6488 f7a8bd bdecb8 fbecc6 a9c8fb dac0f9 b0eae0 ffffff'
    )
  },
  ember: {
    name: 'Ember',
    colors: make(
      '#1c1714',
      '#e8dccf',
      '#ff9e64',
      '#5a4334',
      '2a221d e67e80 a7c080 dbbc7f 7fbbb3 d699b6 83c092 d3c6aa 7a6a5d f09a9c bed79a ecd29b 9ad0c8 e6b4cb a0d6ad fff4e6'
    )
  },
  black: {
    name: 'Black',
    colors: make(
      '#000000',
      '#e6e6e6',
      '#ffffff',
      '#444444',
      '000000 ff5c57 5af78e f3f99d 57a5ff ff6ac1 9aedfe e6e6e6 686868 ff8a86 8cffb0 faffc4 8cc4ff ff97d5 c1f4ff ffffff'
    )
  },
  paper: {
    name: 'Paper (light)',
    colors: make(
      '#fbfaf7',
      '#2c3336',
      '#0f766e',
      '#bfe0dc',
      '2c3336 b4232c 2f7a35 8a6100 1b62b5 8a3fa8 0f766e 6b7579 59646a cf3a43 3d9444 a87900 2f7bd6 a355c2 178f85 1c2224'
    )
  }
};
