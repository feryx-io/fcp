from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PagePlatformWebhookResponseDataItem")



@_attrs_define
class PagePlatformWebhookResponseDataItem:
    """ A platform webhook as the API shows it, without its secret.

        Attributes:
            id (str):
            url (str):
            events (list[str]): Event categories posted (`call`, `queue`, `registration`, …); empty
                is every event.
            enabled (bool):
            signed (bool): Whether deliveries are signed (`X-FCP-Signature`). The secret itself
                is never shown.
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            description (None | str | Unset):
     """

    id: str
    url: str
    events: list[str]
    enabled: bool
    signed: bool
    created_at: datetime.datetime
    updated_at: datetime.datetime
    description: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        url = self.url

        events = self.events



        enabled = self.enabled

        signed = self.signed

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        description: None | str | Unset
        if isinstance(self.description, Unset):
            description = UNSET
        else:
            description = self.description


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "url": url,
            "events": events,
            "enabled": enabled,
            "signed": signed,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if description is not UNSET:
            field_dict["description"] = description

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        url = d.pop("url")

        events = cast(list[str], d.pop("events"))


        enabled = d.pop("enabled")

        signed = d.pop("signed")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_description(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        description = _parse_description(d.pop("description", UNSET))


        page_platform_webhook_response_data_item = cls(
            id=id,
            url=url,
            events=events,
            enabled=enabled,
            signed=signed,
            created_at=created_at,
            updated_at=updated_at,
            description=description,
        )


        page_platform_webhook_response_data_item.additional_properties = d
        return page_platform_webhook_response_data_item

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
