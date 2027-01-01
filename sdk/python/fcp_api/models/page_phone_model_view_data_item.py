from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PagePhoneModelViewDataItem")



@_attrs_define
class PagePhoneModelViewDataItem:
    """ One model as the API shows it: a platform model as a tenant sees it
    (its override laid on), a tenant's own, or a platform row.

        Attributes:
            id (str):
            vendor (str):
            name (str):
            aliases (list[str]):
            line_keys (int): Line keys on the phone: a new device's lines.
            blf (bool):
            video (bool):
            sidecar (bool):
            discontinued (bool): Still matched, not offered for new devices.
            platform (bool): The platform's, offered to every tenant.
            hidden (bool): Not offered to this tenant (its override hides it).
            devices (int): How many of the tenant's devices are it (the platform's view:
                every tenant's).
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            template_id (None | str | Unset): The template a device of the model gets when it names none; unset,
                one is picked by vendor and pattern against the model's names.
            override_id (None | str | Unset): The tenant's override of the platform model, when it has one.
     """

    id: str
    vendor: str
    name: str
    aliases: list[str]
    line_keys: int
    blf: bool
    video: bool
    sidecar: bool
    discontinued: bool
    platform: bool
    hidden: bool
    devices: int
    created_at: datetime.datetime
    updated_at: datetime.datetime
    template_id: None | str | Unset = UNSET
    override_id: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        vendor = self.vendor

        name = self.name

        aliases = self.aliases



        line_keys = self.line_keys

        blf = self.blf

        video = self.video

        sidecar = self.sidecar

        discontinued = self.discontinued

        platform = self.platform

        hidden = self.hidden

        devices = self.devices

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        template_id: None | str | Unset
        if isinstance(self.template_id, Unset):
            template_id = UNSET
        else:
            template_id = self.template_id

        override_id: None | str | Unset
        if isinstance(self.override_id, Unset):
            override_id = UNSET
        else:
            override_id = self.override_id


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "vendor": vendor,
            "name": name,
            "aliases": aliases,
            "line_keys": line_keys,
            "blf": blf,
            "video": video,
            "sidecar": sidecar,
            "discontinued": discontinued,
            "platform": platform,
            "hidden": hidden,
            "devices": devices,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if template_id is not UNSET:
            field_dict["template_id"] = template_id
        if override_id is not UNSET:
            field_dict["override_id"] = override_id

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        vendor = d.pop("vendor")

        name = d.pop("name")

        aliases = cast(list[str], d.pop("aliases"))


        line_keys = d.pop("line_keys")

        blf = d.pop("blf")

        video = d.pop("video")

        sidecar = d.pop("sidecar")

        discontinued = d.pop("discontinued")

        platform = d.pop("platform")

        hidden = d.pop("hidden")

        devices = d.pop("devices")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_template_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        template_id = _parse_template_id(d.pop("template_id", UNSET))


        def _parse_override_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        override_id = _parse_override_id(d.pop("override_id", UNSET))


        page_phone_model_view_data_item = cls(
            id=id,
            vendor=vendor,
            name=name,
            aliases=aliases,
            line_keys=line_keys,
            blf=blf,
            video=video,
            sidecar=sidecar,
            discontinued=discontinued,
            platform=platform,
            hidden=hidden,
            devices=devices,
            created_at=created_at,
            updated_at=updated_at,
            template_id=template_id,
            override_id=override_id,
        )


        page_phone_model_view_data_item.additional_properties = d
        return page_phone_model_view_data_item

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
