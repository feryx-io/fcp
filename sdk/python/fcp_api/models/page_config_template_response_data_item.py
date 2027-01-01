from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PageConfigTemplateResponseDataItem")



@_attrs_define
class PageConfigTemplateResponseDataItem:
    """ Config template response.

        Attributes:
            id (str):
            platform (bool): The platform's, offered to every tenant: read-only to a tenant,
                which copies it to change it.
            name (str):
            vendor (str):
            template_body (str):
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            tenant_id (None | str | Unset): Unset for a platform template (`docs/PHONE_MODELS.md` §3.4).
            overrides (None | str | Unset): For a tenant's copy, the platform template it stands in for.
                Deleting the copy restores the platform's.
            builtin (None | str | Unset): For a platform template seeded from a built-in starter, its vendor.
            model_pattern (None | str | Unset):
            description (None | str | Unset):
     """

    id: str
    platform: bool
    name: str
    vendor: str
    template_body: str
    created_at: datetime.datetime
    updated_at: datetime.datetime
    tenant_id: None | str | Unset = UNSET
    overrides: None | str | Unset = UNSET
    builtin: None | str | Unset = UNSET
    model_pattern: None | str | Unset = UNSET
    description: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        platform = self.platform

        name = self.name

        vendor = self.vendor

        template_body = self.template_body

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id

        overrides: None | str | Unset
        if isinstance(self.overrides, Unset):
            overrides = UNSET
        else:
            overrides = self.overrides

        builtin: None | str | Unset
        if isinstance(self.builtin, Unset):
            builtin = UNSET
        else:
            builtin = self.builtin

        model_pattern: None | str | Unset
        if isinstance(self.model_pattern, Unset):
            model_pattern = UNSET
        else:
            model_pattern = self.model_pattern

        description: None | str | Unset
        if isinstance(self.description, Unset):
            description = UNSET
        else:
            description = self.description


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "platform": platform,
            "name": name,
            "vendor": vendor,
            "template_body": template_body,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id
        if overrides is not UNSET:
            field_dict["overrides"] = overrides
        if builtin is not UNSET:
            field_dict["builtin"] = builtin
        if model_pattern is not UNSET:
            field_dict["model_pattern"] = model_pattern
        if description is not UNSET:
            field_dict["description"] = description

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        platform = d.pop("platform")

        name = d.pop("name")

        vendor = d.pop("vendor")

        template_body = d.pop("template_body")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        def _parse_overrides(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        overrides = _parse_overrides(d.pop("overrides", UNSET))


        def _parse_builtin(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        builtin = _parse_builtin(d.pop("builtin", UNSET))


        def _parse_model_pattern(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        model_pattern = _parse_model_pattern(d.pop("model_pattern", UNSET))


        def _parse_description(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        description = _parse_description(d.pop("description", UNSET))


        page_config_template_response_data_item = cls(
            id=id,
            platform=platform,
            name=name,
            vendor=vendor,
            template_body=template_body,
            created_at=created_at,
            updated_at=updated_at,
            tenant_id=tenant_id,
            overrides=overrides,
            builtin=builtin,
            model_pattern=model_pattern,
            description=description,
        )


        page_config_template_response_data_item.additional_properties = d
        return page_config_template_response_data_item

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
