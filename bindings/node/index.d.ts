export interface ConvertOptions {
  title?: string;
  authors?: string[];
  format?: string;
  language?: string;
  raw?: string;
  toc?: boolean;
  jobs?: number;
}

export interface ConvertSummary {
  chapters: number;
  assets: number;
  bytes: number;
  warnings: number;
}

export function convertSync(
  inputPath: string,
  outputPath: string,
  options?: ConvertOptions | null,
): ConvertSummary;

export function convert(
  inputPath: string,
  outputPath: string,
  options?: ConvertOptions | null,
): Promise<ConvertSummary>;

export function convertBytesSync(
  input: Buffer | string,
  inputFormat: string,
  outputFormat: string,
  options?: ConvertOptions | null,
): Buffer;

export function convertBytes(
  input: Buffer | string,
  inputFormat: string,
  outputFormat: string,
  options?: ConvertOptions | null,
): Promise<Buffer>;
