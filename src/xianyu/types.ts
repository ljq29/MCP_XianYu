import type { ItemChatResult, SendChatMessageResult } from "./chat.js";
import type { ItemSkuResult } from "./sku.js";

export interface SearchInput {
  keyword: string;
  page?: number;
  limit?: number;
}

export interface SearchItem {
  id: string;
  url: string;
  categoryId: string | null;
  title: string;
  summary: string;
  priceText: string | null;
  price: number | null;
  originalPrice: number | null;
  wantText: string | null;
  location: string | null;
  sellerLabels: string[];
  imageUrl: string | null;
}

export interface SearchResult {
  keyword: string;
  page: number;
  pageSize: number;
  totalPages: number | null;
  count: number;
  items: SearchItem[];
}

export interface ItemInput {
  idOrUrl: string;
}

export interface SellerDetail {
  id: string | null;
  name: string | null;
  url: string | null;
  location: string | null;
  lastActive: string | null;
  accountAge: string | null;
  soldText: string | null;
  ratingText: string | null;
}

export interface ItemAttribute {
  name: string;
  value: string;
}

export interface ItemDetail {
  id: string;
  url: string;
  title: string;
  description: string;
  priceText: string | null;
  priceMin: number | null;
  priceMax: number | null;
  shippingText: string | null;
  promotions: string[];
  services: string[];
  wantText: string | null;
  viewText: string | null;
  seller: SellerDetail;
  attributes: ItemAttribute[];
  images: string[];
  fetchedAt: string;
  warnings: string[];
}

export interface ItemImagesInput extends ItemInput {
  indexes?: number[];
}

export interface ItemImageContent {
  index: number;
  url: string;
  mimeType: string;
  data: string;
  byteLength: number;
}

export interface ItemImagesResult {
  id: string;
  totalImages: number;
  count: number;
  images: ItemImageContent[];
}

export interface ChatInput extends ItemInput {
  limit?: number;
}

export interface SendChatMessageInput extends ItemInput {
  text: string;
  confirm: boolean;
}

export interface XianyuToolService {
  search(input: SearchInput): Promise<SearchResult>;
  getItem(input: ItemInput): Promise<ItemDetail>;
  getSkus(input: ItemInput): Promise<ItemSkuResult>;
  getItemImages(input: ItemImagesInput): Promise<ItemImagesResult>;
  getChat(input: ChatInput): Promise<ItemChatResult>;
  sendChatMessage(input: SendChatMessageInput): Promise<SendChatMessageResult>;
}
