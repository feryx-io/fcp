from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PagePstnOfferViewDataItem")



@_attrs_define
class PagePstnOfferViewDataItem:
    """ A tenant a platform account is offered to.

        Attributes:
            account_id (str):
            tenant_id (str):
            may_buy (bool):
            updated_at (str):
            max_numbers (int | None | Unset):
     """

    account_id: str
    tenant_id: str
    may_buy: bool
    updated_at: str
    max_numbers: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        account_id = self.account_id

        tenant_id = self.tenant_id

        may_buy = self.may_buy

        updated_at = self.updated_at

        max_numbers: int | None | Unset
        if isinstance(self.max_numbers, Unset):
            max_numbers = UNSET
        else:
            max_numbers = self.max_numbers


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "account_id": account_id,
            "tenant_id": tenant_id,
            "may_buy": may_buy,
            "updated_at": updated_at,
        })
        if max_numbers is not UNSET:
            field_dict["max_numbers"] = max_numbers

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        account_id = d.pop("account_id")

        tenant_id = d.pop("tenant_id")

        may_buy = d.pop("may_buy")

        updated_at = d.pop("updated_at")

        def _parse_max_numbers(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        max_numbers = _parse_max_numbers(d.pop("max_numbers", UNSET))


        page_pstn_offer_view_data_item = cls(
            account_id=account_id,
            tenant_id=tenant_id,
            may_buy=may_buy,
            updated_at=updated_at,
            max_numbers=max_numbers,
        )


        page_pstn_offer_view_data_item.additional_properties = d
        return page_pstn_offer_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
